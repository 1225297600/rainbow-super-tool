//! Plugin directory management: list / seed bundled / install package /
//! uninstall. On-disk layout:
//!
//!   <data>/plugins/<id>/plugin.toml
//!   <data>/plugins/<id>/bin/<exe>
//!
//! `<data>/state.json` records that bundled packages were seeded once, and
//! which ids the user explicitly removed (those are never re-seeded).

use super::manifest::PluginManifest;
use crate::paths;
use crate::util;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub dir: PathBuf,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
struct State {
    #[serde(default)]
    removed: Vec<String>,
}

fn load_state() -> State {
    std::fs::read_to_string(paths::state_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(st: &State) {
    let _ = paths::ensure_dir(&paths::data_dir());
    if let Ok(json) = serde_json::to_string_pretty(st) {
        let _ = std::fs::write(paths::state_file(), json);
    }
}

/// All valid installed plugins (broken/incompatible directories are skipped).
pub fn installed() -> Vec<InstalledPlugin> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(paths::plugins_dir()) else {
        return out;
    };
    for e in rd.flatten() {
        let dir = e.path();
        if !dir.is_dir() {
            continue;
        }
        if let Ok(manifest) = PluginManifest::load(&dir) {
            out.push(InstalledPlugin { manifest, dir });
        }
    }
    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    out
}

pub fn find(id: &str) -> Option<InstalledPlugin> {
    installed().into_iter().find(|p| p.manifest.id == id)
}

/// Bundled `.rbtp` files found in `paths::bundled_dirs()`.
pub fn bundled_packages() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in paths::bundled_dirs() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("rbtp") {
                out.push(p);
            }
        }
    }
    out
}

/// Install/refresh every bundled package (default plugins) unless the user
/// removed it before. Also replaces an installed copy when the bundled build
/// is newer or was left by an incompatible older host. Returns ids installed
/// or upgraded just now.
pub fn ensure_bundled(actor: &str) -> Vec<String> {
    let st = load_state();
    let mut newly = Vec::new();
    for pkg in bundled_packages() {
        let Ok(bytes) = std::fs::read(&pkg) else {
            continue;
        };
        let sha = util::sha256_hex(&bytes);
        match inspect_archive(&bytes, Some(&sha)) {
            Ok(m) => {
                if st.removed.contains(&m.id) {
                    continue;
                }
                if let Some(cur) = find(&m.id) {
                    if cur.manifest.version == m.version {
                        continue;
                    }
                }
                if extract_archive(&bytes, &m).is_ok() {
                    crate::audit::log(
                        actor,
                        "plugin.install",
                        &m.id,
                        "ok",
                        &format!("bundled v{} (default plugin)", m.version),
                    );
                    newly.push(m.id);
                }
            }
            Err(e) => {
                crate::audit::log(
                    actor,
                    "plugin.install",
                    pkg.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                    "error",
                    &e,
                );
            }
        }
    }
    save_state(&st);
    newly
}

/// Plugin directories that exist but are unusable (e.g. installed by an older
/// incompatible host or corrupted). Returns `(id, reason)` sorted by id.
pub fn incompatible() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(paths::plugins_dir()) else {
        return out;
    };
    for e in rd.flatten() {
        let dir = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if !dir.is_dir() || name.starts_with('.') {
            continue;
        }
        if let Err(reason) = PluginManifest::load(&dir) {
            let id = name.trim_start_matches('.').to_string();
            out.push((id, reason));
        }
    }
    out.sort();
    out
}

/// Install a `.rbtp` package from a local file (no index / sha pin — the file
/// itself is the trust boundary). Logs `plugin.install`.
pub fn install_from_file(path: &std::path::Path, actor: &str) -> Result<PluginManifest, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if meta.len() > 64 * 1024 * 1024 {
        return Err("plugin package is too large (limit 64 MiB)".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    install_archive(&bytes, None, actor)
}

fn inspect_archive(bytes: &[u8], expected_sha: Option<&str>) -> Result<PluginManifest, String> {
    if let Some(want) = expected_sha {
        let got = util::sha256_hex(bytes);
        if !want.eq_ignore_ascii_case(&got) {
            return Err(format!("sha256 mismatch: expected {want}, got {got}"));
        }
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("not a valid plugin package: {e}"))?;
    let mut text = String::new();
    {
        let mut f = archive
            .by_name("plugin.toml")
            .map_err(|_| "package has no plugin.toml at its root".to_string())?;
        f.read_to_string(&mut text)
            .map_err(|e| format!("read plugin.toml: {e}"))?;
    }
    let m: PluginManifest = toml::from_str(&text).map_err(|e| format!("parse plugin.toml: {e}"))?;
    m.validate()?;
    // A plugin package only ever contains plugin.toml + bin/<exe>. Anything
    // else (traversal, nested junk, extra files) is refused up front.
    for i in 0..archive.len() {
        let f = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = f.enclosed_name() else {
            return Err("unsafe path inside plugin package".into());
        };
        let s = name.to_string_lossy().replace('\\', "/");
        let ok = s == "plugin.toml" || (s.starts_with("bin/") && !s.ends_with('/'));
        if !ok {
            return Err(format!("unexpected entry in plugin package: {s}"));
        }
    }
    Ok(m)
}

fn extract_archive(bytes: &[u8], manifest: &PluginManifest) -> Result<PathBuf, String> {
    let root = paths::plugins_dir();
    paths::ensure_dir(&root).map_err(|e| e.to_string())?;
    let tmp = root.join(format!(".{}.tmp", manifest.id));
    let final_dir = root.join(&manifest.id);
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("not a valid plugin package: {e}"))?;
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = f.enclosed_name().map(|p| p.to_path_buf()) else {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err("unsafe path inside plugin package".into());
        };
        let out = tmp.join(&rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        std::fs::write(&out, &buf).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = f.unix_mode().unwrap_or(0o644);
            // executables in bin/ must be runnable even if the zip lost its mode
            let mode =
                if rel.components().next().and_then(|c| c.as_os_str().to_str()) == Some("bin") {
                    0o755
                } else {
                    mode
                };
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
        }
    }
    let exe = manifest.exec_path(&tmp);
    if !exe.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!(
            "plugin package is missing its executable ({})",
            manifest.exec
        ));
    }
    let _ = std::fs::remove_dir_all(&final_dir);
    std::fs::rename(&tmp, &final_dir).map_err(|e| {
        let _ = std::fs::remove_dir_all(&tmp);
        format!("install plugin {}: {e}", manifest.id)
    })?;
    Ok(final_dir)
}

/// Verify + install a `.rbtp` from bytes. Logs `plugin.install`.
pub fn install_archive(
    bytes: &[u8],
    expected_sha: Option<&str>,
    actor: &str,
) -> Result<PluginManifest, String> {
    let manifest = match inspect_archive(bytes, expected_sha) {
        Ok(m) => m,
        Err(e) => {
            crate::audit::log(actor, "plugin.install", "package", "error", &e);
            return Err(e);
        }
    };
    if let Err(e) = extract_archive(bytes, &manifest) {
        crate::audit::log(actor, "plugin.install", &manifest.id, "error", &e);
        return Err(e);
    }
    let mut st = load_state();
    st.removed.retain(|x| x != &manifest.id);
    save_state(&st);
    crate::audit::log(
        actor,
        "plugin.install",
        &manifest.id,
        "ok",
        &format!("v{}", manifest.version),
    );
    Ok(manifest)
}

/// Remove an installed plugin. The caller is responsible for the typed
/// confirmation (`plugin.uninstall`); this only records the audit entry.
pub fn uninstall(id: &str, actor: &str) -> Result<(), String> {
    let Some(p) = find(id) else {
        let e = format!("plugin '{id}' is not installed");
        crate::audit::log(actor, "plugin.uninstall", id, "error", &e);
        return Err(e);
    };
    if let Err(e) = std::fs::remove_dir_all(&p.dir) {
        let msg = format!("remove {}: {e}", p.dir.display());
        crate::audit::log(actor, "plugin.uninstall", id, "error", &msg);
        return Err(msg);
    }
    let mut st = load_state();
    if !st.removed.contains(&p.manifest.id) {
        st.removed.push(p.manifest.id.clone());
    }
    save_state(&st);
    crate::audit::log(
        actor,
        "plugin.uninstall",
        id,
        "ok",
        &format!("removed v{}", p.manifest.version),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_rejects_corrupt_and_bad_sha() {
        assert!(inspect_archive(b"not a zip", None).is_err());
        assert!(inspect_archive(b"not a zip", Some("deadbeef"))
            .unwrap_err()
            .contains("sha256"));
    }

    #[test]
    fn extract_refuses_path_traversal() {
        // Build a tiny zip in memory with an escaping name.
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts: zip::write::SimpleFileOptions = Default::default();
            w.start_file("../evil.txt", opts).unwrap();
            std::io::Write::write_all(&mut w, b"x").unwrap();
            w.finish().unwrap();
        }
        let m = PluginManifest {
            id: "evil".into(),
            name: "evil".into(),
            version: "0".into(),
            description: String::new(),
            protocol: 2,
            exec: "bin/x".into(),
            kind: "view".into(),
            default: false,
        };
        assert!(extract_archive(&buf, &m).is_err());
    }
}
