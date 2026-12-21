//! CJK font loading (same approach as bt-scan / scan-app): pick a system CJK
//! font we can prove ab_glyph can parse, append it to egui's font families.
//! Set `RBST_FONT=/path/to/font.ttf` to override.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::path::PathBuf;

const MAX_FONT_BYTES: u64 = 40 * 1024 * 1024;

pub struct Installed {
    #[allow(dead_code)] // kept for logs/tests
    pub path: Option<PathBuf>,
    pub error: Option<String>,
}

fn candidates() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("RBST_FONT") {
        if !p.trim().is_empty() {
            v.push(PathBuf::from(p));
        }
    }
    if cfg!(windows) {
        v.extend(
            [
                r"C:\Windows\Fonts\simhei.ttf",
                r"C:\Windows\Fonts\simsun.ttc",
                r"C:\Windows\Fonts\msyh.ttc",
                r"C:\Windows\Fonts\MicrosoftYaHei.ttf",
            ]
            .iter()
            .map(PathBuf::from),
        );
    } else if cfg!(target_os = "macos") {
        v.extend(
            [
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/Hiragino Sans GB.ttc",
            ]
            .iter()
            .map(PathBuf::from),
        );
    } else {
        v.extend(
            [
                "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
                "/usr/share/fonts/truetype/droid/DroidSansFallback.ttf",
                "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
                "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/truetype/arphic/uming.ttc",
                "/usr/share/fonts/truetype/arphic/ukai.ttc",
            ]
            .iter()
            .map(PathBuf::from),
        );
        v.extend(scan_dirs(&[
            "/usr/share/fonts/truetype",
            "/usr/share/fonts/opentype",
            "/usr/local/share/fonts",
        ]));
    }
    v
}

fn scan_dirs(dirs: &[&str]) -> Vec<PathBuf> {
    const KEYS: [&str; 6] = ["fallback", "cjk", "hei", "song", "noto", "wqy"];
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else {
            continue;
        };
        for sub in rd.flatten() {
            let p = sub.path();
            if !p.is_dir() {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&p) else {
                continue;
            };
            for e in rd.flatten() {
                let f = e.path();
                let Some(name) = f.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                let lower = name.to_lowercase();
                if !(lower.ends_with(".ttf") || lower.ends_with(".ttc") || lower.ends_with(".otf"))
                {
                    continue;
                }
                if KEYS.iter().any(|k| lower.contains(k)) {
                    out.push(f);
                }
            }
        }
    }
    out
}

/// Bigger default text styles so the UI is comfortable to read.
fn apply_text_styles(ctx: &egui::Context) {
    use eframe::egui::{FontFamily, FontId, TextStyle};
    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (
            TextStyle::Heading,
            FontId::new(26.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(17.0, FontFamily::Proportional)),
        (
            TextStyle::Monospace,
            FontId::new(15.0, FontFamily::Monospace),
        ),
        (
            TextStyle::Button,
            FontId::new(16.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(14.0, FontFamily::Proportional),
        ),
    ]
    .into();
    ctx.set_style(style);
}

pub fn install(ctx: &egui::Context) -> Installed {
    apply_text_styles(ctx);
    let mut defs = FontDefinitions::default();
    for path in candidates() {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > MAX_FONT_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        // epaint panics on unparseable font bytes — verify first.
        if ab_glyph::FontVec::try_from_vec_and_index(bytes.clone(), 0).is_err() {
            continue;
        }
        defs.font_data.insert(
            "cjk".to_owned(),
            std::sync::Arc::new(FontData::from_owned(bytes)),
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(list) = defs.families.get_mut(&family) {
                list.push("cjk".to_owned());
            }
        }
        ctx.set_fonts(defs);
        return Installed {
            path: Some(path),
            error: None,
        };
    }
    Installed {
        path: None,
        error: Some(
            "no CJK font found: Chinese labels will render as boxes. \
             Set RBST_FONT=/path/to/a/simhei.ttf (or .ttc/.otf) and restart."
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_cjk_font_on_this_machine() {
        let ctx = egui::Context::default();
        let got = install(&ctx);
        assert!(got.error.is_none(), "no usable CJK font: {:?}", got.error);
        assert!(got.path.is_some());
    }
}
