// Title keys from Switch tickets (.tik).

use std::io::Read;
use std::path::{Path, PathBuf};

pub enum TitleKey {
    /// Titlekek-encrypted, as `--titlekey` expects.
    Common(String),
    /// Encrypted to one console's RSA key, so unusable here.
    Personalized,
}

pub fn read(path: &Path) -> Result<TitleKey, String> {
    // The header ends by 0x382; don't load a large file picked by mistake.
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(0x400).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    let sig_type = data
        .get(..4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .ok_or("not a ticket")?;
    // Signature type + signature + padding.
    let body = match sig_type {
        0x10000 | 0x10003 => 4 + 0x200 + 0x3C,
        0x10001 | 0x10004 => 4 + 0x100 + 0x3C,
        0x10002 | 0x10005 => 4 + 0x3C + 0x40,
        _ => return Err("not a ticket".into()),
    };
    let body = data.get(body..body + 0x142).ok_or("truncated ticket")?;
    match body[0x141] {
        0 => Ok(TitleKey::Common(
            body[0x40..0x50]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        )),
        _ => Ok(TitleKey::Personalized),
    }
}

/// The .tik files in `dir`.
pub fn find(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut tickets: Vec<_> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("tik")))
        .collect();
    tickets.sort();
    tickets
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket(sig_type: u32, body_at: usize, key_type: u8) -> PathBuf {
        let mut data = vec![0u8; body_at + 0x180];
        data[..4].copy_from_slice(&sig_type.to_le_bytes());
        data[body_at + 0x40..body_at + 0x50].copy_from_slice(&[0xab; 16]);
        data[body_at + 0x141] = key_type;
        let path = std::env::temp_dir().join(format!("hactool-gui-{sig_type:x}-{key_type}.tik"));
        std::fs::write(&path, data).unwrap();
        path
    }

    #[test]
    fn reads_common_key() {
        for (sig, at) in [(0x10000, 0x240), (0x10004, 0x140), (0x10005, 0x80)] {
            let Ok(TitleKey::Common(key)) = read(&ticket(sig, at, 0)) else {
                panic!()
            };
            assert_eq!(key, "ab".repeat(16));
        }
    }

    #[test]
    fn rejects_personalized_and_junk() {
        assert!(matches!(
            read(&ticket(0x10004, 0x140, 1)),
            Ok(TitleKey::Personalized)
        ));
        assert!(read(&ticket(0x1234, 0x140, 0)).is_err());
    }
}
