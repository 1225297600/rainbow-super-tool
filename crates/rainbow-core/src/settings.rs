//! Settings persisted at `<data>/settings.toml`.
//!
//! Language: English by default; toggling the language in the GUI / CLI TUI
//! saves the choice here (`lang = "zh"` / `"en"`) and the next launch starts
//! in that language. `RBST_LANG=zh|en` still overrides for a single run
//! without being written back.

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
    /// Optional HTTP(S) proxy, e.g. "http://127.0.0.1:7897". Empty = use env.
    pub proxy: String,
    /// UI language remembered from the last manual toggle: "zh" / "en" / "" (English).
    pub lang: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            refresh_ms: 1000,
            index_url: DEFAULT_INDEX_URL.to_string(),
            update_url: DEFAULT_UPDATE_URL.to_string(),
            proxy: String::new(),
            lang: String::new(),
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

    /// If `settings.proxy` is set and no proxy env var is present, export
    /// `RBST_PROXY` so `net::get_bytes` picks it up (GUI launched from a
    /// desktop menu has no shell env).
    /// Apply the saved language unless `RBST_LANG` overrides this run.
    pub fn apply_lang(&self) {
        let env = std::env::var("RBST_LANG").ok();
        if let Some(zh) = resolve_lang(&self.lang, env.as_deref()) {
            crate::i18n::set_zh(zh);
        }
    }

    pub fn apply_proxy_env(&self) {
        let p = self.proxy.trim();
        if p.is_empty() || crate::net::proxy_from_env().is_some() {
            return;
        }
        std::env::set_var("RBST_PROXY", p);
    }
}

/// Language resolution: an explicit `RBST_LANG` (`zh*` / `en*`) wins for this
/// run; otherwise the saved preference (`zh*` / `en*`) applies; else None.
pub fn resolve_lang(saved: &str, env: Option<&str>) -> Option<bool> {
    let parse = |v: &str| {
        let v = v.trim().to_ascii_lowercase();
        if v.starts_with("zh") {
            Some(true)
        } else if v.starts_with("en") {
            Some(false)
        } else {
            None
        }
    };
    env.and_then(parse).or_else(|| parse(saved))
}

/// Persist the language chosen by a manual toggle (written once per toggle).
pub fn save_lang(zh: bool) {
    let mut s = load();
    let want = if zh { "zh" } else { "en" };
    if s.lang == want {
        return;
    }
    s.lang = want.to_string();
    let _ = save(&s);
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

    #[test]
    fn language_precedence_env_over_saved() {
        assert_eq!(resolve_lang("", None), None);
        assert_eq!(resolve_lang("zh", None), Some(true));
        assert_eq!(resolve_lang("en", None), Some(false));
        assert_eq!(resolve_lang("", Some("zh_CN")), Some(true));
        assert_eq!(
            resolve_lang("zh", Some("en")),
            Some(false),
            "env wins for this run"
        );
        assert_eq!(
            resolve_lang("zh", Some("")),
            Some(true),
            "empty env falls back to saved"
        );
        assert_eq!(resolve_lang("fr", None), None);
    }

    #[test]
    fn lang_roundtrips_through_toml() {
        let dir = std::env::temp_dir().join(format!("rbt-settings-lang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.toml");
        let mut s = Settings::default();
        s.lang = "zh".into();
        save_to(&p, &s).unwrap();
        let back = load_from(&p);
        assert_eq!(back.lang, "zh");
        assert_eq!(back, s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
