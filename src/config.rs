use std::io;
use std::path::PathBuf;

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn home_dir() -> Option<PathBuf> {
    env_path(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
}

fn config_file() -> Option<PathBuf> {
    let dir = if cfg!(windows) {
        env_path("APPDATA")
    } else if cfg!(target_os = "macos") {
        home_dir().map(|h| h.join("Library/Application Support"))
    } else {
        env_path("XDG_CONFIG_HOME").or_else(|| home_dir().map(|h| h.join(".config")))
    };
    dir.map(|d| d.join("hactool-gui").join("config.txt"))
}

/// The saved keyset path, if one was saved.
pub fn saved_keys() -> io::Result<Option<String>> {
    let Some(path) = config_file() else {
        return Ok(None);
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(text
        .lines()
        .find_map(|l| l.strip_prefix("keys="))
        .filter(|s| !s.is_empty())
        .map(str::to_string))
}

/// `~/.switch/prod.keys` if present, as hactool itself looks there.
pub fn default_keys() -> String {
    home_dir()
        .map(|h| h.join(".switch").join("prod.keys"))
        .filter(|p| p.is_file())
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

pub fn save_keys(keys: &str) -> io::Result<()> {
    let Some(path) = config_file() else {
        return Err(io::Error::other(
            "no settings folder (APPDATA or HOME isn't set)",
        ));
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format!("keys={keys}\n"))
}
