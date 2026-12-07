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

/// Saved keyset path, else `~/.switch/prod.keys` if present.
pub fn load_keys() -> String {
    let saved = config_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| {
            text.lines()
                .find_map(|l| l.strip_prefix("keys="))
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });
    saved
        .or_else(|| {
            home_dir()
                .map(|h| h.join(".switch").join("prod.keys"))
                .filter(|p| p.is_file())
                .map(|p| p.display().to_string())
        })
        .unwrap_or_default()
}

pub fn save_keys(keys: &str) {
    if let Some(path) = config_file() {
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let _ = std::fs::write(path, format!("keys={keys}\n"));
    }
}
