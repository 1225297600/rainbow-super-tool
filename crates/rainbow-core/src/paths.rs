//! Data / config / bundled-plugin locations.
//!
//! Linux:   $RBST_DATA_DIR, else $XDG_DATA_HOME/rainbow-super-tool, else ~/.local/share/rainbow-super-tool
//! Windows: $RBST_DATA_DIR, else %APPDATA%\rainbow-super-tool

use crate::version::APP_ID;
use std::path::{Path, PathBuf};

pub fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("RBST_DATA_DIR") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if cfg!(windows) {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return PathBuf::from(appdata).join(APP_ID);
            }
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join(APP_ID);
        }
    }
    home_dir().join(".local").join("share").join(APP_ID)
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}
pub fn plugins_dir() -> PathBuf {
    data_dir().join("plugins")
}
pub fn cache_dir() -> PathBuf {
    data_dir().join("cache")
}
pub fn downloads_dir() -> PathBuf {
    cache_dir().join("downloads")
}
pub fn settings_file() -> PathBuf {
    data_dir().join("settings.toml")
}
/// Marker recording that bundled plugins were seeded once (so an explicitly
/// removed default plugin is not resurrected on every start).
pub fn state_file() -> PathBuf {
    data_dir().join("state.json")
}

/// Directories searched for bundled `.rbtp` plugin packages, in order.
pub fn bundled_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(p) = std::env::var("RBST_BUNDLED_DIR") {
        if !p.trim().is_empty() {
            v.push(PathBuf::from(p));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("plugins")); // Windows layout: <install>\plugins
            v.push(dir.join("..").join("lib").join(APP_ID).join("plugins")); // Linux deb: /usr/lib/...
            v.push(dir.join("..").join("share").join(APP_ID).join("plugins")); // /usr/share/...
        }
    }
    // dev fallback: repo target/bundled (only useful when running from a checkout)
    if cfg!(debug_assertions) {
        let dev = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("bundled");
        v.push(dev);
    }
    v
}

pub fn ensure_dir(p: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(p)
}
