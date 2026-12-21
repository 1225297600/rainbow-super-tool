//! Settings persisted at `<data>/settings.toml`. Language is deliberately NOT
//! here (same rule as bt-scan: English by default, `RBST_LANG=zh` per run).

use crate::paths;
use serde::{Deserialize, Serialize};

pub const DEFAULT_INDEX_URL: &str =
    "https://github.com/1225297600/rainbow-super-tool/releases/latest/download/plugins-index.json";
pub const DEFAULT_UPDATE_URL: &str =
    "https://github.com/1225297600/rainbow-super-tool/releases/latest/download/update.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// System-info refresh period in milliseconds (top-like).
    pub refresh_ms: u64,
    pub index_url: String,
    pub update_url: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            refresh_ms: 1000,
            index_url: DEFAULT_INDEX_URL.to_string(),
            update_url: DEFAULT_UPDATE_URL.to_string(),
        }
    }
}

impl Settings {
    pub fn refresh(&self) -> u64 {
        self.refresh_ms.clamp(200, 60_000)
    }
    pub fn index_url(&self) -> String {
        env_override("RBST_INDEX_URL").unwrap_or_else(|| self.index_url.clone())
    }
    pub fn update_url(&self) -> String {
        env_override("RBST_UPDATE_URL").unwrap_or_else(|| self.update_url.clone())
    }
}

fn env_override(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

/// Load from the standard path; broken/missing file -> defaults (never fatal).
pub fn load() -> Settings {
    load_from(&paths::settings_file())
}

pub fn load_from(path: &std::path::Path) -> Settings {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| toml::from_str::<Settings>(&s).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) -> Result<(), String> {
    save_to(&paths::settings_file(), s)
}

pub fn save_to(path: &std::path::Path, s: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = toml::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_clamp() {
        let dir = std::env::temp_dir().join(format!("rbt-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.toml");
        let mut s = Settings::default();
        s.refresh_ms = 50;
        assert_eq!(s.refresh(), 200, "clamped to 200ms minimum");
        save_to(&p, &s).unwrap();
        assert_eq!(load_from(&p), s);
        std::fs::write(&p, "this is not toml :::").unwrap();
        assert_eq!(load_from(&p), Settings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
