//! `plugin.toml` — what a plugin is, which protocol it speaks, what to run.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// Wire protocol version; must equal `rainbow_core::version::PROTOCOL`.
    #[serde(default)]
    pub protocol: u32,
    /// Executable relative to the plugin directory.
    pub exec: String,
    /// "view" (poll-able information view) — the only kind in v1.
    #[serde(default = "default_kind")]
    pub kind: String,
    /// Bundled/default-installed plugin shipped with the installer.
    #[serde(default)]
    pub default: bool,
}

fn default_kind() -> String {
    "view".to_string()
}

impl PluginManifest {
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join("plugin.toml");
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let m: PluginManifest =
            toml::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))?;
        m.validate()?;
        Ok(m)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty()
            || !self
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err(format!(
                "invalid plugin id {:?} (lowercase letters, digits, '-' and '_' only)",
                self.id
            ));
        }
        if self.protocol != crate::version::PROTOCOL {
            return Err(format!(
                "plugin {} speaks protocol {}, this host speaks {}",
                self.id,
                self.protocol,
                crate::version::PROTOCOL
            ));
        }
        if self.exec.trim().is_empty() {
            return Err("empty exec in plugin.toml".into());
        }
        Ok(())
    }

    /// Executable path inside a plugin directory, with `.exe` on Windows.
    pub fn exec_path(&self, dir: &Path) -> std::path::PathBuf {
        let mut p = dir.join(&self.exec);
        if cfg!(windows) && p.extension().and_then(|e| e.to_str()) != Some("exe") {
            let with_ext = p.with_extension("exe");
            if with_ext.exists() || !p.exists() {
                p = with_ext;
            }
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PluginManifest {
        PluginManifest {
            id: "system-info".into(),
            name: "System Info".into(),
            version: "0.1.0".into(),
            description: String::new(),
            protocol: 1,
            exec: "bin/rainbow-plugin-system-info".into(),
            kind: "view".into(),
            default: true,
        }
    }

    #[test]
    fn parses_and_validates() {
        let dir = std::env::temp_dir().join(format!("rbt-manifest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("plugin.toml"),
            r#"
id = "system-info"
name = "System Info"
version = "0.1.0"
protocol = 1
exec = "bin/rainbow-plugin-system-info"
default = true
"#,
        )
        .unwrap();
        let m = PluginManifest::load(&dir).unwrap();
        assert_eq!(m, sample());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_bad_protocol_and_id() {
        let mut m = sample();
        m.protocol = 99;
        assert!(m.validate().is_err());
        m.protocol = 1;
        m.id = "../evil".into();
        assert!(m.validate().is_err());
    }
}
