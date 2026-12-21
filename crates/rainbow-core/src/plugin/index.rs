//! Remote plugin index (`plugins/index.json` on the repo's main branch or in
//! release assets) and install-from-index.

use super::manager;
use super::manifest::PluginManifest;
use crate::settings::Settings;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PluginIndex {
    #[serde(default)]
    pub plugins: Vec<IndexEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct IndexEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// Direct download URL of the `.rbtp` package (a zip).
    pub url: String,
    /// sha256 of the `.rbtp` file, lowercase hex.
    pub sha256: String,
    #[serde(default)]
    pub protocol: u32,
    /// "linux-x64" / "windows-x64" / "any" (empty = any).
    #[serde(default)]
    pub platform: String,
}

impl IndexEntry {
    pub fn matches_this_platform(&self) -> bool {
        self.platform.is_empty()
            || self.platform == "any"
            || self.platform == crate::util::platform_tag()
    }
}

pub fn fetch(settings: &Settings) -> Result<PluginIndex, String> {
    let url = settings.index_url();
    crate::net::get_json::<PluginIndex>(&url)
}

/// Download, verify sha256, extract and install. Audit + confirm are the
/// caller's job (`plugin.install` is a Simple confirmation).
pub fn install_from_index(
    settings: &Settings,
    id: &str,
    actor: &str,
) -> Result<PluginManifest, String> {
    let idx = fetch(settings)?;
    let entry = idx
        .plugins
        .iter()
        .find(|p| p.id == id && p.matches_this_platform())
        .or_else(|| idx.plugins.iter().find(|p| p.id == id))
        .ok_or_else(|| format!("plugin '{id}' not found in the index"))?;
    let bytes = crate::net::get_bytes(&entry.url)?;
    manager::install_archive(&bytes, Some(&entry.sha256), actor)
}
