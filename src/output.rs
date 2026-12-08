use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub enum Destination {
    Check,
    Reuse,
    Sibling,
}

pub fn prepare(path: &Path, choice: Destination) -> io::Result<Option<PathBuf>> {
    let path = std::path::absolute(path)?;
    if matches!(choice, Destination::Sibling) {
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("No sibling folder available"))?;
        for index in 2.. {
            let mut candidate = OsString::from(name);
            candidate.push(format!("_{index}"));
            let candidate = path.with_file_name(candidate);
            match fs::create_dir(&candidate) {
                Ok(()) => return Ok(Some(candidate)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
    fs::create_dir_all(&path)?;
    if matches!(choice, Destination::Check) && fs::read_dir(&path)?.next().transpose()?.is_some() {
        return Ok(None);
    }
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occupied_destination_offers_a_new_sibling() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("hactool-output-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("game_out");
        assert_eq!(prepare(&path, Destination::Check)?, Some(path.clone()));
        fs::write(path.join("old"), b"keep")?;
        assert_eq!(prepare(&path, Destination::Check)?, None);
        fs::create_dir(root.join("game_out_2"))?;
        assert_eq!(
            prepare(&path, Destination::Sibling)?,
            Some(root.join("game_out_3"))
        );
        assert_eq!(prepare(&path, Destination::Reuse)?, Some(path.clone()));
        assert_eq!(fs::read(path.join("old"))?, b"keep");
        fs::remove_dir_all(root)
    }
}
