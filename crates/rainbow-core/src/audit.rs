//! Operation log: one JSON object per line, one file per UTC day, under
//! `<data>/logs/audit-YYYY-MM-DD.jsonl`. Every plugin install/uninstall, update
//! download, config change and refused/failed destructive op goes through
//! `log()`. Both the CLI (`rbt log`) and the GUI (bottom panel + Logs page)
//! read the same files.

use crate::paths;
use crate::util;
use serde::{Deserialize, Serialize};
use std::io::Write;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    pub ts: String,
    pub actor: String,
    pub action: String,
    pub target: String,
    pub result: String,
    #[serde(default)]
    pub detail: String,
}

/// Append one entry. Never panics: an unwritable log must not take the tool down.
pub fn log(actor: &str, action: &str, target: &str, result: &str, detail: &str) {
    let now = util::now_unix();
    let entry = Entry {
        ts: util::now_rfc3339(),
        actor: actor.to_string(),
        action: action.to_string(),
        target: target.to_string(),
        result: result.to_string(),
        detail: detail.to_string(),
    };
    let dir = paths::logs_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let file = dir.join(format!("audit-{}.jsonl", util::date_utc(now)));
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        if let Ok(line) = serde_json::to_string(&entry) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Read the newest `limit` entries (oldest first). Missing/partial files are skipped.
pub fn tail(limit: usize) -> Vec<Entry> {
    if limit == 0 {
        return Vec::new();
    }
    let dir = paths::logs_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("audit-") && n.ends_with(".jsonl"))
                .unwrap_or(false)
        })
        .collect();
    files.sort();
    let mut out: Vec<Entry> = Vec::new();
    for path in files.iter().rev() {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let mut chunk: Vec<Entry> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
            .collect();
        chunk.append(&mut out);
        out = chunk;
        if out.len() >= limit {
            break;
        }
    }
    if out.len() > limit {
        out.drain(..out.len() - limit);
    }
    out
}

/// One-line rendering for TUI/GUI panels.
pub fn format_line(e: &Entry) -> String {
    let hms = if e.ts.len() >= 19 {
        &e.ts[11..19]
    } else {
        &e.ts
    };
    let mut s = format!(
        "{hms} [{}] {} {} -> {}",
        e.actor, e.action, e.target, e.result
    );
    if !e.detail.is_empty() {
        s.push_str(" — ");
        s.push_str(&e.detail);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_roundtrips_and_formats() {
        let e = Entry {
            ts: "2026-12-21T10:00:00Z".into(),
            actor: "cli".into(),
            action: "plugin.install".into(),
            target: "system-info".into(),
            result: "ok".into(),
            detail: "v0.1.0".into(),
        };
        let line = serde_json::to_string(&e).unwrap();
        assert_eq!(serde_json::from_str::<Entry>(&line).unwrap(), e);
        assert_eq!(
            format_line(&e),
            "10:00:00 [cli] plugin.install system-info -> ok — v0.1.0"
        );
    }
}
