//! Boot History plugin: lists recent boots (start / end = restart times) from
//! `journalctl --list-boots` and lets the user open one boot to read its
//! journal logs (`journalctl -b <idx>`), newest line first and colourised by
//! syslog priority.

use rainbow_core::plugin::sdk::{serve, Handler};
use rainbow_core::view::{Row, Section, View, ViewAction, ViewItem};
use serde_json::{json, Value};
use std::sync::OnceLock;

const MAX_BOOTS: usize = 12;
const LOG_LINES: usize = 800;
const LOG_LINE_CHARS: usize = 400;

const C_RED: &str = "\x1b[38;2;255;45;85m";
const C_ORANGE: &str = "\x1b[38;2;255;149;0m";
const C_GREEN: &str = "\x1b[38;2;52;199;89m";
const C_GRAY: &str = "\x1b[38;2;138;138;138m";
const C_RESET: &str = "\x1b[0m";

#[derive(Clone, Debug, PartialEq)]
struct Boot {
    idx: i64,
    id: String,
    start: String,
    end: String,
}

/// Parse the tabular output of `journalctl --list-boots --no-pager`:
/// ` -1 <32-hex-id> Mon 2026-12-21 08:56:33 CST—Mon 2026-12-21 14:35:32 CST`
fn parse_list_boots(text: &str) -> Vec<Boot> {
    let mut boots = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let Ok(idx) = parts[0].parse::<i64>() else {
            continue;
        };
        let id = parts[1].to_string();
        let rest = parts[2..].join(" ");
        let (start, end) = match rest
            .split_once('\u{2014}')
            .or_else(|| rest.split_once(" - "))
        {
            Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
            None => (rest.clone(), String::new()),
        };
        boots.push(Boot {
            idx,
            id,
            start,
            end,
        });
    }
    // Newest boot (index 0) first, capped to the most recent MAX_BOOTS.
    boots.sort_by(|a, b| b.idx.cmp(&a.idx));
    boots.truncate(MAX_BOOTS);
    boots
}

fn run_journalctl(args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("journalctl")
        .args(args)
        .output()
        .map_err(|e| format!("journalctl: {e} (systemd journal is required)"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("journalctl {} failed ({})", args.join(" "), out.status)
        } else {
            format!("journalctl: {err}")
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

// ---------- journal JSON parsing / formatting ----------

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    ts_us: i64,
    priority: u8,
    host: String,
    ident: String,
    message: String,
}

fn parse_json_entry(line: &str) -> Option<Entry> {
    let v: Value = serde_json::from_str(line).ok()?;
    let ts_us = v
        .get("__REALTIME_TIMESTAMP")
        .and_then(|x| x.as_str())
        .and_then(|s| s.parse::<i64>().ok())?;
    let priority = v
        .get("PRIORITY")
        .and_then(|p| {
            p.as_str()
                .map(|s| s.to_string())
                .or_else(|| p.as_u64().map(|n| n.to_string()))
        })
        .and_then(|s| s.parse::<u8>().ok())
        .unwrap_or(5);
    let host = v
        .get("_HOSTNAME")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let ident = v
        .get("SYSLOG_IDENTIFIER")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("_COMM").and_then(|x| x.as_str()))
        .unwrap_or("-")
        .to_string();
    let message = v
        .get("MESSAGE")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    Some(Entry {
        ts_us,
        priority,
        host,
        ident,
        message,
    })
}

/// Local UTC offset in seconds (from `date +%z`; 0 when unavailable).
fn local_offset_secs() -> i64 {
    static OFF: OnceLock<i64> = OnceLock::new();
    *OFF.get_or_init(|| {
        std::process::Command::new("date")
            .arg("+%z")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| parse_offset(s.trim()))
            .unwrap_or(0)
    })
}

fn parse_offset(s: &str) -> Option<i64> {
    let bytes = s.as_bytes();
    if bytes.len() < 5 {
        return None;
    }
    let sign = match bytes[0] {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return None,
    };
    let hh: i64 = s[1..3].parse().ok()?;
    let mm: i64 = s[3..5].parse().ok()?;
    Some(sign * (hh * 3600 + mm * 60))
}

/// Days since Unix epoch → (year, month, day), Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn format_local_iso(usec: i64, off_secs: i64) -> String {
    let total = usec.div_euclid(1_000_000) + off_secs;
    let days = total.div_euclid(86_400);
    let secs = total.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let sign = if off_secs < 0 { '-' } else { '+' };
    let ao = off_secs.abs();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}{:02}",
        y,
        m,
        d,
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60,
        sign,
        ao / 3600,
        (ao % 3600) / 60
    )
}

fn priority_color(p: u8) -> &'static str {
    match p {
        0..=3 => C_RED,
        4 => C_ORANGE,
        5 => "",
        6..=7 => C_GRAY,
        _ => "",
    }
}

/// Strip control characters (except tab) so a log line cannot break the
/// terminal frame or inject its own escape sequences.
fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c == '\t' {
                ' '
            } else if (c as u32) < 0x20 || c as u32 == 0x7f {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s.to_string()
    }
}

fn paint(color: &str, line: &str) -> String {
    if color.is_empty() {
        line.to_string()
    } else {
        format!("{color}{line}{C_RESET}")
    }
}

fn format_entry(e: &Entry, off_secs: i64) -> String {
    let ts = format_local_iso(e.ts_us, off_secs);
    let ident = if e.host.is_empty() {
        e.ident.clone()
    } else {
        format!("{} {}", e.host, e.ident)
    };
    let raw = sanitize(&format!("{ts} {ident}: {}", e.message));
    paint(
        priority_color(e.priority),
        &truncate_chars(&raw, LOG_LINE_CHARS),
    )
}

/// Keyword-based colouring used only when `journalctl -o json` is unavailable.
fn heuristic_color(line: &str) -> &'static str {
    let l = line.to_ascii_lowercase();
    if [
        "error", "err=", "fail", "fatal", "panic", "denied", "segfault", "critical", "oom-kill",
    ]
    .iter()
    .any(|k| l.contains(k))
    {
        C_RED
    } else if ["warn", "deprecated", "timeout", "timed out", "retry"]
        .iter()
        .any(|k| l.contains(k))
    {
        C_ORANGE
    } else if [
        "started",
        "reached target",
        "listening",
        "succeeded",
        "finished",
    ]
    .iter()
    .any(|k| l.contains(k))
    {
        C_GREEN
    } else {
        ""
    }
}

/// Turn raw journal JSON output into newest-first coloured lines.
fn lines_from_json(text: &str) -> Option<Vec<String>> {
    let mut entries: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        entries.push(parse_json_entry(line)?);
    }
    entries.reverse(); // newest first
    let off = local_offset_secs();
    Some(entries.iter().map(|e| format_entry(e, off)).collect())
}

/// Fallback: newest-first lines from `short-iso` output with heuristic colour.
fn lines_from_short_iso(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| truncate_chars(&sanitize(l), LOG_LINE_CHARS))
        .collect();
    lines.reverse();
    lines
        .into_iter()
        .map(|l| {
            let c = heuristic_color(&l);
            paint(c, &l)
        })
        .collect()
}

struct BootLogPlugin {
    boots: Result<Vec<Boot>, String>,
    /// Selected boot index; `None` shows the boot list.
    selected: Option<i64>,
    logs: Result<Vec<String>, String>,
    errors_only: bool,
    lang_zh: bool,
    exit: bool,
}

impl BootLogPlugin {
    fn new() -> Self {
        let boots = load_boots();
        Self {
            boots,
            selected: None,
            logs: Ok(Vec::new()),
            errors_only: false,
            lang_zh: false,
            exit: false,
        }
    }

    fn t<'a>(&self, en: &'a str, zh: &'a str) -> &'a str {
        if self.lang_zh {
            zh
        } else {
            en
        }
    }

    fn refresh_boots(&mut self) {
        self.boots = load_boots();
        self.selected = None;
        self.logs = Ok(Vec::new());
    }

    fn load_logs(&mut self, idx: i64) {
        let idx_s = idx.to_string();
        let n_s = LOG_LINES.to_string();
        let mut json_args: Vec<&str> = vec!["-b", &idx_s, "-o", "json", "--no-pager", "-n", &n_s];
        if self.errors_only {
            json_args.push("-p");
            json_args.push("err");
        }
        let json_res = run_journalctl(&json_args);
        if let Ok(text) = &json_res {
            if let Some(lines) = lines_from_json(text) {
                self.logs = Ok(lines);
                return;
            }
        }
        // Fallback to short-iso lines (heuristic colouring) if JSON output is
        // unsupported/failed. Surface the json error only if this also fails.
        let mut args: Vec<&str> = vec!["-b", &idx_s, "-o", "short-iso", "--no-pager", "-n", &n_s];
        if self.errors_only {
            args.push("-p");
            args.push("err");
        }
        self.logs = match run_journalctl(&args) {
            Ok(text) => Ok(lines_from_short_iso(&text)),
            Err(e) => Err(match json_res {
                Err(je) => je,
                Ok(_) => e,
            }),
        };
    }

    fn build_view(&self) -> View {
        match self.selected {
            None => self.build_list_view(),
            Some(idx) => self.build_log_view(idx),
        }
    }

    fn build_list_view(&self) -> View {
        let mut view = View {
            title: self
                .t("Boot History (journalctl)", "启动记录（journalctl）")
                .to_string(),
            ..View::default()
        };
        let mut rows = Vec::new();
        match &self.boots {
            Ok(boots) => {
                rows.push(Row {
                    label: self.t("Status", "状态").to_string(),
                    value: self.t("OK", "正常").to_string(),
                    note: String::new(),
                });
                rows.push(Row {
                    label: self.t("Boots shown", "显示启动次数").into(),
                    value: boots.len().to_string(),
                    note: String::new(),
                });
                rows.push(Row {
                    label: self.t("Source", "数据来源").into(),
                    value: "journalctl --list-boots".into(),
                    note: String::new(),
                });
                rows.push(Row {
                    label: self.t("Hint", "提示").into(),
                    value: self
                        .t(
                            "Select a boot and press Enter to read its journal logs",
                            "选中一次启动并回车查看该次的 journal 日志",
                        )
                        .into(),
                    note: String::new(),
                });
                for b in boots {
                    let current = b.idx == 0;
                    let label = format!(
                        "{} {:>3}{}",
                        self.t("boot", "启动"),
                        b.idx,
                        if current {
                            format!(" [{}]", self.t("current", "本次"))
                        } else {
                            String::new()
                        }
                    );
                    let detail = if b.end.is_empty() {
                        format!("{}", b.start)
                    } else {
                        format!("{} → {}", b.start, b.end)
                    };
                    view.items.push(ViewItem {
                        id: b.idx.to_string(),
                        label,
                        detail,
                        selected: false,
                    });
                }
            }
            Err(e) => {
                rows.push(Row {
                    label: self.t("Status", "状态").to_string(),
                    value: e.clone(),
                    note: String::new(),
                });
            }
        }
        view.sections.push(Section {
            title: self.t("Overview", "概览").to_string(),
            rows,
            meters: vec![],
        });
        view.actions.push(ViewAction {
            id: "refresh".into(),
            label: self.t("Refresh boot list", "刷新启动列表").into(),
            key: "f".into(),
            input: String::new(),
            prompt: false,
        });
        view
    }

    fn build_log_view(&self, idx: i64) -> View {
        let mut view = View {
            title: format!(
                "{} — {} {}",
                self.t("Boot History (journalctl)", "启动记录（journalctl）"),
                self.t("boot", "启动"),
                idx
            ),
            ..View::default()
        };
        let mut rows = Vec::new();
        if let Ok(boots) = &self.boots {
            if let Some(b) = boots.iter().find(|b| b.idx == idx) {
                rows.push(Row {
                    label: self.t("Start", "启动时间").into(),
                    value: b.start.clone(),
                    note: String::new(),
                });
                rows.push(Row {
                    label: self.t("End / restart", "结束/重启时间").into(),
                    value: b.end.clone(),
                    note: String::new(),
                });
                rows.push(Row {
                    label: self.t("Boot ID", "启动 ID").into(),
                    value: b.id.clone(),
                    note: String::new(),
                });
            }
        }
        rows.push(Row {
            label: self.t("Filter", "过滤").into(),
            value: if self.errors_only {
                self.t("errors only (priority <= err)", "只看错误（优先级 <= err）")
                    .to_string()
            } else {
                self.t("all lines", "全部日志").to_string()
            },
            note: String::new(),
        });
        rows.push(Row {
            label: self.t("Order", "排序").into(),
            value: self.t("newest line first", "最新日志在最上面").to_string(),
            note: String::new(),
        });
        rows.push(Row {
            label: self.t("Colors", "颜色").into(),
            value: self
                .t(
                    "red = err and above, orange = warning, gray = debug",
                    "红 = err 及以上，橙 = 警告(warning)，灰 = 调试(debug)",
                )
                .to_string(),
            note: String::new(),
        });
        rows.push(Row {
            label: self.t("Lines", "行数").into(),
            value: match &self.logs {
                Ok(l) => format!("{} ({} {})", l.len(), self.t("last", "最近"), LOG_LINES),
                Err(_) => "0".into(),
            },
            note: String::new(),
        });
        view.sections.push(Section {
            title: self.t("Boot", "本次启动").to_string(),
            rows,
            meters: vec![],
        });
        match &self.logs {
            Ok(lines) => {
                if lines.is_empty() {
                    view.lines = vec![self
                        .t(
                            "(no journal lines for this filter)",
                            "（该过滤条件下没有日志）",
                        )
                        .to_string()];
                } else {
                    view.lines = lines.clone();
                }
            }
            Err(e) => {
                view.lines = vec![format!("{}: {e}", self.t("error", "错误"))];
            }
        }
        view.actions.push(ViewAction {
            id: "boots".into(),
            label: self.t("Back to boot list", "返回启动列表").into(),
            key: "b".into(),
            input: String::new(),
            prompt: false,
        });
        view.actions.push(ViewAction {
            id: "errors".into(),
            label: if self.errors_only {
                self.t("Show all lines", "显示全部日志").into()
            } else {
                self.t("Errors only", "只看错误").into()
            },
            key: "e".into(),
            input: String::new(),
            prompt: false,
        });
        view.actions.push(ViewAction {
            id: "reload".into(),
            label: self.t("Reload logs", "刷新日志").into(),
            key: "g".into(),
            input: String::new(),
            prompt: false,
        });
        view
    }

    fn action(&mut self, name: &str, arg: &Value) -> Result<Value, String> {
        match name {
            "select" => {
                let raw = arg.get("item").and_then(|v| v.as_str()).unwrap_or("");
                let idx: i64 = raw.parse().map_err(|_| format!("bad boot index '{raw}'"))?;
                let exists = self
                    .boots
                    .as_ref()
                    .map(|b| b.iter().any(|x| x.idx == idx))
                    .unwrap_or(false);
                if !exists {
                    return Err(format!("no such boot index {idx}"));
                }
                self.selected = Some(idx);
                self.load_logs(idx);
                Ok(json!({"selected": idx}))
            }
            "boots" => {
                self.selected = None;
                self.logs = Ok(Vec::new());
                Ok(json!({"selected": Value::Null}))
            }
            "errors" => {
                self.errors_only = !self.errors_only;
                if let Some(idx) = self.selected {
                    self.load_logs(idx);
                }
                Ok(json!({"errors_only": self.errors_only}))
            }
            "reload" => {
                if let Some(idx) = self.selected {
                    self.load_logs(idx);
                }
                Ok(json!({"reloaded": true}))
            }
            "refresh" => {
                self.refresh_boots();
                Ok(json!({"refreshed": true}))
            }
            other => Err(format!(
                "unknown action '{other}' (select|boots|errors|reload|refresh)"
            )),
        }
    }
}

fn load_boots() -> Result<Vec<Boot>, String> {
    run_journalctl(&["--list-boots", "--no-pager"]).map(|t| parse_list_boots(&t))
}

impl Handler for BootLogPlugin {
    fn handle(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "describe" => Ok(json!({
                "protocol": rainbow_core::version::PROTOCOL,
                "id": "boot-log",
                "name": self.t("Boot History", "启动记录"),
                "version": env!("CARGO_PKG_VERSION"),
                "views": ["boot-log"],
                "actions": ["select", "boots", "errors", "reload", "refresh"],
            })),
            "poll" => {
                self.lang_zh = params
                    .get("lang")
                    .and_then(|v| v.as_str())
                    .map(|s| s.starts_with("zh"))
                    .unwrap_or(false);
                serde_json::to_value(self.build_view()).map_err(|e| e.to_string())
            }
            "action" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let arg = params.get("arg").cloned().unwrap_or(Value::Null);
                self.action(name, &arg)
            }
            "shutdown" => {
                self.exit = true;
                Ok(json!({"bye": true}))
            }
            other => Err(format!("unsupported method '{other}'")),
        }
    }

    fn should_exit(&self) -> bool {
        self.exit
    }
}

fn main() {
    if std::env::args().any(|a| a == "--once") {
        let zh = std::env::var("RBST_LANG")
            .map(|v| v.starts_with("zh"))
            .unwrap_or(false);
        let mut p = BootLogPlugin::new();
        p.lang_zh = zh;
        print!("{}", p.build_view().plain_text());
        return;
    }
    let mut p = BootLogPlugin::new();
    serve(&mut p);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_journalctl_list_boots() {
        let text = " -2 00dd88d974ce43dfb9b8fbbb644898ce Thu 2026-12-17 08:42:11 CST—Fri 2026-12-18 18:00:09 CST\n -1 4697ece70cb649229eb41f7d4d0d9618 Mon 2026-12-21 08:56:33 CST—Mon 2026-12-21 14:35:32 CST\n  0 b7a44108969949e3a89e9f57a4114c92 Mon 2026-12-21 14:35:47 CST—Mon 2026-12-21 15:56:57 CST\n";
        let boots = parse_list_boots(text);
        assert_eq!(boots.len(), 3);
        assert_eq!(boots[0].idx, 0);
        assert_eq!(boots[0].id, "b7a44108969949e3a89e9f57a4114c92");
        assert_eq!(boots[0].start, "Mon 2026-12-21 14:35:47 CST");
        assert_eq!(boots[0].end, "Mon 2026-12-21 15:56:57 CST");
        assert_eq!(boots[1].idx, -1);
        assert_eq!(boots[2].idx, -2);
    }

    #[test]
    fn skips_header_and_bad_lines() {
        let text = "-- No entries --\n\n  0 abcdef Mon 2026-12-21 14:35:47 CST—Mon 2026-12-21 15:56:57 CST\n";
        let boots = parse_list_boots(text);
        assert_eq!(boots.len(), 1);
        assert_eq!(boots[0].idx, 0);
    }

    #[test]
    fn parses_json_entry_and_colors_by_priority() {
        let line = r#"{"__REALTIME_TIMESTAMP":"1797933171361028","PRIORITY":"3","_HOSTNAME":"board","SYSLOG_IDENTIFIER":"kernel","MESSAGE":"something failed"}"#;
        let e = parse_json_entry(line).unwrap();
        assert_eq!(e.priority, 3);
        assert_eq!(e.host, "board");
        assert_eq!(e.ident, "kernel");
        assert_eq!(e.message, "something failed");
        assert_eq!(priority_color(3), C_RED);
        assert_eq!(priority_color(4), C_ORANGE);
        assert_eq!(priority_color(5), "");
        assert_eq!(priority_color(7), C_GRAY);
        // 2026-12-22T17:52:51+0800 for that timestamp
        let out = format_entry(&e, 8 * 3600);
        assert!(out.starts_with(C_RED));
        assert!(out.contains("2026-12-22T17:52:51+0800 board kernel: something failed"));
        assert!(out.ends_with(C_RESET));
    }

    #[test]
    fn json_lines_are_reversed_newest_first() {
        let text = concat!(
            r#"{"__REALTIME_TIMESTAMP":"1000000","PRIORITY":"6","_HOSTNAME":"h","SYSLOG_IDENTIFIER":"a","MESSAGE":"older"}"#,
            "\n",
            r#"{"__REALTIME_TIMESTAMP":"2000000","PRIORITY":"6","_HOSTNAME":"h","SYSLOG_IDENTIFIER":"a","MESSAGE":"newer"}"#,
            "\n"
        );
        let lines = lines_from_json(text).unwrap();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("newer"));
        assert!(lines[1].contains("older"));
        assert!(lines[0].contains(C_GRAY));
        // Garbage is rejected so the caller can fall back to short-iso.
        assert!(lines_from_json("not json").is_none());
    }

    #[test]
    fn short_iso_fallback_reverses_and_heuristics() {
        let text =
            "2026-12-22T10:00:00+0800 h kernel: old\n2026-12-22T10:00:01+0800 h app: ERROR bad\n";
        let lines = lines_from_short_iso(text);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("ERROR bad"));
        assert!(lines[0].starts_with(C_RED));
        assert!(lines[1].contains("old"));
    }

    #[test]
    fn formats_local_time_and_sanitizes() {
        assert_eq!(parse_offset("+0800"), Some(8 * 3600));
        assert_eq!(parse_offset("-0530"), Some(-(5 * 3600 + 1800)));
        assert_eq!(parse_offset("bad"), None);
        assert_eq!(format_local_iso(0, 0), "1970-01-01T00:00:00+0000");
        assert_eq!(format_local_iso(0, 8 * 3600), "1970-01-01T08:00:00+0800");
        assert_eq!(sanitize("a\x1b[31mb\nc"), "a [31mb c");
        let e = Entry {
            ts_us: 0,
            priority: 5,
            host: String::new(),
            ident: "x".into(),
            message: "plain".into(),
        };
        let s = format_entry(&e, 0);
        assert!(!s.contains('\x1b'));
        assert!(s.contains("1970-01-01T00:00:00+0000 x: plain"));
    }
}
