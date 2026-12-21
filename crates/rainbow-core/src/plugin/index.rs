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
    /// "linux-x64" / "linux-arm64" / "any" (empty = any).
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

/// Entries usable on this platform, one per plugin id: an exact-platform
/// package wins over an `any` / empty-platform one, and other platforms'
/// packages are dropped. Every UI/CLI page must render the same list that
/// selection logic indexes into (they used to diverge: TUI rendered all
/// platforms but only selectable on the filtered subset).
pub fn platform_entries(entries: &[IndexEntry]) -> Vec<IndexEntry> {
    let tag = crate::util::platform_tag();
    let mut out: Vec<IndexEntry> = Vec::new();
    for e in entries.iter().filter(|e| e.matches_this_platform()) {
        if let Some(pos) = out.iter().position(|x| x.id == e.id) {
            if out[pos].platform != tag && e.platform == tag {
                out[pos] = e.clone();
            }
        } else {
            out.push(e.clone());
        }
    }
    out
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

#[cfg(test)]
mod platform_tests {
    use super::*;

    fn entry(id: &str, platform: &str) -> IndexEntry {
        IndexEntry {
            id: id.into(),
            name: id.into(),
            version: "1.0.0".into(),
            description: String::new(),
            url: format!("https://example.invalid/{id}-{platform}.rbtp"),
            sha256: String::new(),
            protocol: 2,
            platform: platform.into(),
        }
    }

    #[test]
    fn platform_entries_filters_and_dedupes_preferring_exact_platform() {
        let tag = crate::util::platform_tag();
        let other = if tag == "linux-x64" {
            "linux-arm64"
        } else {
            "linux-x64"
        };
        let all = vec![
            entry("a", other),
            entry("a", tag),
            entry("b", other),
            entry("a", "any"),
            entry("b", tag),
        ];
        let got = platform_entries(&all);
        let ids: Vec<&str> = got.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b"]);
        assert!(got.iter().all(|e| e.platform == tag));
    }
}
