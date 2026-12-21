//! Update design (reserved page + commands):
//!
//! `update.json` is published as a GitHub Release asset next to the installers:
//!
//! ```json
//! { "version": "0.1.0", "notes": "...", "published_at": "2026-12-21",
//!   "assets": [ {"platform":"linux-x64","name":"...deb","url":"...","sha256":"..."} ] }
//! ```
//!
//! `check()` compares it with the running version; `download()` fetches the
//! asset for this platform into `<data>/cache/downloads/` and verifies sha256;
//! `install()` is reserved for a future self-updater and currently returns the
//! path of the downloaded installer with an instruction to run it.

use crate::settings::Settings;
use crate::util;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UpdateInfo {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub assets: Vec<UpdateAsset>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UpdateAsset {
    pub platform: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    UpToDate { current: String, latest: String },
    Available(UpdateInfo),
}

pub fn is_newer(current: &str, latest: &str) -> bool {
    match (
        semver::Version::parse(current.trim_start_matches('v')),
        semver::Version::parse(latest.trim_start_matches('v')),
    ) {
        (Ok(c), Ok(l)) => l > c,
        _ => latest.trim_start_matches('v') != current.trim_start_matches('v'),
    }
}

pub fn fetch(settings: &Settings) -> Result<UpdateInfo, String> {
    let url = settings.update_url();
    crate::net::get_json::<UpdateInfo>(&url)
}

pub fn check(settings: &Settings) -> Result<Check, String> {
    let info = fetch(settings)?;
    let current = crate::version::VERSION.to_string();
    if is_newer(&current, &info.version) {
        Ok(Check::Available(info))
    } else {
        Ok(Check::UpToDate {
            current,
            latest: info.version,
        })
    }
}

/// Download progress percentage (0–100) when the total size is known.
pub fn progress_percent(done: u64, total: Option<u64>) -> Option<f64> {
    total
        .filter(|t| *t > 0)
        .map(|t| (done as f64 * 100.0 / t as f64).clamp(0.0, 100.0))
}

/// Human-readable download progress like `"59% (2.6 / 4.5 MiB)"`, or
/// `"… (2.6 MiB)"` when the server gave no Content-Length.
pub fn progress_text(done: u64, total: Option<u64>) -> String {
    let mib = done as f64 / 1_048_576.0;
    match total.filter(|t| *t > 0) {
        Some(t) => format!(
            "{:.0}% ({mib:.1} / {:.1} MiB)",
            (done as f64 * 100.0 / t as f64).clamp(0.0, 100.0),
            t as f64 / 1_048_576.0
        ),
        None => format!("… ({mib:.1} MiB)"),
    }
}

pub fn asset_for_platform<'a>(info: &'a UpdateInfo, platform: &str) -> Option<&'a UpdateAsset> {
    info.assets.iter().find(|a| a.platform == platform)
}

/// Download this platform's asset to `<data>/cache/downloads/`, verify sha256.
pub fn download(info: &UpdateInfo, actor: &str) -> Result<PathBuf, String> {
    download_with_progress(info, actor, &mut |_, _| {})
}

/// Same as [`download`], reporting bytes received through `progress`.
pub fn download_with_progress(
    info: &UpdateInfo,
    actor: &str,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    let tag = util::platform_tag();
    let asset = asset_for_platform(info, tag)
        .ok_or_else(|| format!("no update asset for platform '{tag}'"))?;
    let dir = crate::paths::downloads_dir();
    crate::paths::ensure_dir(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(&asset.name);
    match crate::net::get_bytes_with_progress(&asset.url, progress) {
        Ok(bytes) => {
            if !asset.sha256.is_empty() {
                let got = util::sha256_hex(&bytes);
                if !asset.sha256.eq_ignore_ascii_case(&got) {
                    let e = format!("sha256 mismatch: expected {}, got {got}", asset.sha256);
                    crate::audit::log(actor, "update.download", &info.version, "error", &e);
                    return Err(e);
                }
            }
            std::fs::write(&dest, bytes).map_err(|e| e.to_string())?;
            crate::audit::log(
                actor,
                "update.download",
                &info.version,
                "ok",
                &dest.display().to_string(),
            );
            Ok(dest)
        }
        Err(e) => {
            crate::audit::log(actor, "update.download", &info.version, "error", &e);
            Err(e)
        }
    }
}

/// Reserved hook for self-update. v0.1 deliberately stops at "run this file".
pub fn install(installer: &std::path::Path, actor: &str) -> Result<String, String> {
    crate::audit::log(
        actor,
        "update.install",
        &crate::version::VERSION,
        "reserved",
        &installer.display().to_string(),
    );
    if !installer.exists() {
        return Err(format!("installer not found: {}", installer.display()));
    }
    Ok(format!(
        "self-update is reserved for a future release: close the app and run {}",
        installer.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("1.0.0", "1.0.1"));
    }

    #[test]
    fn picks_platform_asset() {
        let info = UpdateInfo {
            version: "0.2.0".into(),
            notes: String::new(),
            published_at: String::new(),
            assets: vec![UpdateAsset {
                platform: "linux-x64".into(),
                name: "x.deb".into(),
                url: "https://example.invalid/x.deb".into(),
                sha256: "00".into(),
            }],
        };
        assert!(asset_for_platform(&info, "linux-x64").is_some());
        assert!(asset_for_platform(&info, "linux-arm64").is_none());
    }

    #[test]
    fn progress_formatting() {
        assert_eq!(progress_percent(50, Some(200)), Some(25.0));
        assert_eq!(progress_percent(5, Some(0)), None);
        assert_eq!(progress_percent(5, None), None);
        assert_eq!(progress_percent(300, Some(200)), Some(100.0));
        assert_eq!(progress_text(0, Some(4_718_592)), "0% (0.0 / 4.5 MiB)");
        assert!(progress_text(2_621_440, Some(4_718_592)).starts_with("56% (2.5 / 4.5 MiB"));
        assert_eq!(progress_text(1_048_576, None), "… (1.0 MiB)");
    }

    #[test]
    fn reserved_install_reports_missing_file() {
        let p = std::env::temp_dir().join("rbt-no-such-installer.bin");
        let e = install(&p, "test").unwrap_err();
        assert!(e.contains("installer not found"));
    }
}
