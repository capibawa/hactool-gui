use std::io::Read;
use std::path::Path;

/// An input type hactool's `--intype` accepts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileType {
    Nca,
    Xci,
    Pfs0,
    Romfs,
    Hfs0,
    Npdm,
    Pk11,
    Pk21,
    Ini1,
    Kip1,
    Nso0,
    Nax0,
    Save,
    Keygen,
}

use FileType::*;

/// Signatures at fixed offsets. NCA and package2 headers are encrypted, so they have none.
const MAGICS: &[(usize, &[u8], FileType)] = &[
    (0, b"PFS0", Pfs0),
    (0, b"HFS0", Hfs0),
    (0, b"META", Npdm),
    (0, b"KIP1", Kip1),
    (0, b"INI1", Ini1),
    (0, b"NSO0", Nso0),
    // RomFS starts with its header size.
    (0, &[0x50, 0, 0, 0, 0, 0, 0, 0], Romfs),
    (0x20, b"NAX0", Nax0),
    (0x100, b"HEAD", Xci),
    (0x100, b"DISF", Save),
];

impl FileType {
    pub const ALL: [Self; 14] = [
        Nca, Xci, Pfs0, Romfs, Hfs0, Npdm, Pk11, Pk21, Ini1, Kip1, Nso0, Nax0, Save, Keygen,
    ];

    /// hactool's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Nca => "nca",
            Xci => "xci",
            Pfs0 => "pfs0",
            Romfs => "romfs",
            Hfs0 => "hfs0",
            Npdm => "npdm",
            Pk11 => "pk11",
            Pk21 => "pk21",
            Ini1 => "ini1",
            Kip1 => "kip1",
            Nso0 => "nso0",
            Nax0 => "nax0",
            Save => "save",
            Keygen => "keygen",
        }
    }

    /// Its name in the UI.
    pub fn label(self) -> &'static str {
        match self {
            Nca => "NCA",
            Xci => "XCI",
            Pfs0 => "PFS0",
            Romfs => "RomFS",
            Hfs0 => "HFS0",
            Npdm => "NPDM",
            Pk11 => "Package1",
            Pk21 => "Package2",
            Ini1 => "INI1",
            Kip1 => "KIP1",
            Nso0 => "NSO0",
            Nax0 => "NAX0",
            Save => "Save",
            Keygen => "BOOT0",
        }
    }

    /// Whether hactool can inspect it without a keyset or title key.
    pub fn inspects_without_keys(self) -> bool {
        matches!(self, Pfs0 | Hfs0 | Romfs | Npdm | Kip1 | Nso0 | Ini1)
    }

    /// Whether extracting writes anything. hactool derives BOOT0's keys and prints them, which
    /// Inspect already does.
    pub fn extracts(self) -> bool {
        self != Keygen
    }

    /// By extension, then by well-known dump name, then by magic bytes.
    pub fn detect(path: &Path) -> Option<Self> {
        let lower = |s: &std::ffi::OsStr| s.to_string_lossy().to_lowercase();
        let ext = path.extension().map(lower).unwrap_or_default();
        let by_ext = match ext.as_str() {
            "nsp" => Some(Pfs0),
            "kip" => Some(Kip1),
            "nso" => Some(Nso0),
            "ini" => Some(Ini1),
            e => Self::ALL.into_iter().find(|t| t.name() == e),
        };
        let by_name = || match path.file_stem().map(lower).as_deref() {
            Some("package1") => Some(Pk11),
            Some("package2") => Some(Pk21),
            Some("boot0") => Some(Keygen),
            _ => None,
        };
        // Unreadable files stay unknown; running them reports the real error.
        by_ext.or_else(by_name).or_else(|| sniff(path))
    }
}

fn sniff(path: &Path) -> Option<FileType> {
    let mut head = Vec::with_capacity(0x104);
    std::fs::File::open(path)
        .ok()?
        .take(0x104)
        .read_to_end(&mut head)
        .ok()?;
    MAGICS
        .iter()
        .find(|(offset, magic, _)| head.get(*offset..offset + magic.len()) == Some(*magic))
        .map(|(_, _, ty)| *ty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_types_by_extension_name_and_magic() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("hactool-detect-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let detect = |name: &str, data: &[u8]| -> std::io::Result<Option<FileType>> {
            let path = dir.join(name);
            std::fs::write(&path, data)?;
            Ok(FileType::detect(&path))
        };
        let mut xci = vec![0; 0x200];
        xci[0x100..0x104].copy_from_slice(b"HEAD");
        assert_eq!(detect("game.NSP", b"")?, Some(Pfs0));
        assert_eq!(detect("main.nso", b"")?, Some(Nso0));
        assert_eq!(detect("package2", b"")?, Some(Pk21));
        assert_eq!(detect("main", b"NSO0....")?, Some(Nso0));
        assert_eq!(detect("cart.bin", &xci)?, Some(Xci));
        assert_eq!(
            detect("romfs.bin", &[0x50, 0, 0, 0, 0, 0, 0, 0, 1])?,
            Some(Romfs)
        );
        assert_eq!(detect("unknown", b"junk")?, None);
        std::fs::remove_dir_all(dir)
    }
}
