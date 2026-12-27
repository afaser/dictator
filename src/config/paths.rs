use std::path::PathBuf;

pub fn config_path() -> PathBuf {
    config_dir().join("config.kdl")
}

pub fn key_path() -> PathBuf {
    config_dir().join("zen.key")
}

fn config_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));
    base.join("dictator")
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}
