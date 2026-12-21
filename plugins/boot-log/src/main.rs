//! Boot History plugin: lists recent boots (start / end = restart times) from
//! `journalctl --list-boots` and lets the user open one boot to read its
//! journal logs (`journalctl -b <idx>`).

use rainbow_core::plugin::sdk::{serve, Handler};
use rainbow_core::view::{Row, Section, View, ViewAction, ViewItem};
use serde_json::{json, Value};

const MAX_BOOTS: usize = 12;
const LOG_LINES: usize = 800;
const LOG_LINE_CHARS: usize = 400;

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
        let mut args: Vec<String> = vec![
            "-b".into(),
            idx.to_string(),
            "-o".into(),
            "short-iso".into(),
            "--no-pager".into(),
            "-n".into(),
            LOG_LINES.to_string(),
        ];
        if self.errors_only {
            args.push("-p".into());
            args.push("err".into());
        }
        let argv: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        self.logs = run_journalctl(&argv).map(|text| {
            text.lines()
                .map(|l| {
                    if l.chars().count() > LOG_LINE_CHARS {
                        format!("{}…", l.chars().take(LOG_LINE_CHARS).collect::<String>())
                    } else {
                        l.to_string()
                    }
                })
                .collect()
        });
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
        });
        view.actions.push(ViewAction {
            id: "reload".into(),
            label: self.t("Reload logs", "刷新日志").into(),
            key: "g".into(),
            input: String::new(),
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
}
