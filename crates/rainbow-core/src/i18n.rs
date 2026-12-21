//! Tiny bilingual helper (English default, Chinese optional) — same convention
//! as bt-scan: English is the first argument, `RBST_LANG=zh` picks Chinese, the
//! choice is never written to disk.

use std::sync::atomic::{AtomicBool, Ordering};

static ZH: AtomicBool = AtomicBool::new(false);

pub fn set_zh(on: bool) {
    ZH.store(on, Ordering::Relaxed);
}

pub fn apply_env() {
    if let Ok(v) = std::env::var("RBST_LANG") {
        let v = v.to_ascii_lowercase();
        if v.starts_with("zh") {
            set_zh(true);
        } else if v.starts_with("en") {
            set_zh(false);
        }
    }
}

pub fn is_zh() -> bool {
    ZH.load(Ordering::Relaxed)
}

pub fn t(en: &'static str, zh: &'static str) -> &'static str {
    if is_zh() {
        zh
    } else {
        en
    }
}
