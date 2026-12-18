// File counts from the archive headers hactool leaves unencrypted, for extraction progress.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::filetype::FileType;

/// How many files extracting `path` as `ty` saves; hactool prints a "Saving" line for each.
/// `None` for types whose count is encrypted or unlisted, and for unreadable files, which
/// running reports properly.
pub fn file_count(path: &Path, ty: FileType) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    match ty {
        FileType::Pfs0 => header(&mut file, 0, b"PFS0").map(|h| h.num_files),
        FileType::Hfs0 => header(&mut file, 0, b"HFS0").map(|h| h.num_files),
        FileType::Xci => xci(&mut file),
        _ => None,
    }
}

struct Header {
    num_files: u64,
    string_table_size: u64,
}

/// The PFS0 or HFS0 header at `at`, if `magic` is there.
fn header(file: &mut File, at: u64, magic: &[u8; 4]) -> Option<Header> {
    let mut raw = [0; 12];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut raw).ok()?;
    let word = |i: usize| u64::from(u32::from_le_bytes(raw[i..i + 4].try_into().unwrap()));
    (raw[..4] == *magic).then(|| Header {
        num_files: word(4),
        string_table_size: word(8),
    })
}

/// The files in all of an XCI's partitions, as hactool's `--outdir` extraction saves them.
fn xci(file: &mut File) -> Option<u64> {
    const ROOT_OFFSET_AT: u64 = 0x130;
    const HEADER_SIZE: u64 = 0x10;
    const ENTRY_SIZE: u64 = 0x40;
    let mut word = [0; 8];
    file.seek(SeekFrom::Start(ROOT_OFFSET_AT)).ok()?;
    file.read_exact(&mut word).ok()?;
    let root_at = u64::from_le_bytes(word);
    let root = header(file, root_at, b"HFS0")?;
    // hactool rejects more partitions than these.
    if root.num_files > 4 {
        return None;
    }
    let entries_at = root_at.checked_add(HEADER_SIZE)?;
    let data_at = entries_at
        .checked_add(root.num_files * ENTRY_SIZE)?
        .checked_add(root.string_table_size)?;
    let mut total = 0;
    for i in 0..root.num_files {
        file.seek(SeekFrom::Start(entries_at + i * ENTRY_SIZE))
            .ok()?;
        file.read_exact(&mut word).ok()?;
        let partition = header(
            file,
            data_at.checked_add(u64::from_le_bytes(word))?,
            b"HFS0",
        )?;
        total += partition.num_files;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PFS0 or HFS0 header with `count` empty entries of `entry_size`.
    fn archive(magic: &[u8; 4], count: u32, entry_size: usize) -> Vec<u8> {
        let mut data = magic.to_vec();
        data.extend(count.to_le_bytes());
        data.extend(0u32.to_le_bytes()); // String table size.
        data.extend(0u32.to_le_bytes());
        data.resize(data.len() + count as usize * entry_size, 0);
        data
    }

    #[test]
    fn counts_files_from_unencrypted_headers() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("hactool-count-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let count = |name: &str, data: &[u8], ty| -> std::io::Result<Option<u64>> {
            let path = dir.join(name);
            std::fs::write(&path, data)?;
            Ok(file_count(&path, ty))
        };

        assert_eq!(
            count("a.nsp", &archive(b"PFS0", 3, 0x18), FileType::Pfs0)?,
            Some(3)
        );
        assert_eq!(
            count("a.hfs0", &archive(b"HFS0", 2, 0x40), FileType::Hfs0)?,
            Some(2)
        );
        assert_eq!(count("junk.nsp", b"not an archive", FileType::Pfs0)?, None);
        assert_eq!(
            count("a.nca", &archive(b"PFS0", 3, 0x18), FileType::Nca)?,
            None
        );

        // Root partition table at 0x200 naming two partitions, of 5 and 7 files.
        let mut xci = vec![0; 0x200];
        xci[0x130..0x138].copy_from_slice(&0x200u64.to_le_bytes());
        let mut root = archive(b"HFS0", 2, 0x40);
        let first = archive(b"HFS0", 5, 0x40);
        root[0x10..0x18].copy_from_slice(&0u64.to_le_bytes());
        root[0x50..0x58].copy_from_slice(&(first.len() as u64).to_le_bytes());
        xci.extend(root);
        xci.extend(first);
        xci.extend(archive(b"HFS0", 7, 0x40));
        assert_eq!(count("a.xci", &xci, FileType::Xci)?, Some(12));

        std::fs::remove_dir_all(dir)
    }
}
