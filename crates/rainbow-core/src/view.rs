//! The generic "view" schema that plugins return and both UIs render.
//! A plugin never draws anything itself: it replies with a `View`, the CLI
//! renders it as aligned label/value rows + text meters, the GUI as cards.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct View {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub sections: Vec<Section>,
    /// Time-series curves (last N samples, oldest first).
    #[serde(default)]
    pub charts: Vec<Chart>,
    /// Optional selectable list (e.g. boot entries, device-tree nodes).
    /// Activating an item sends the plugin action `select` with
    /// `{"item": "<id>"}`.
    #[serde(default)]
    pub items: Vec<ViewItem>,
    /// Optional action buttons / hotkeys declared by the plugin.
    #[serde(default)]
    pub actions: Vec<ViewAction>,
    /// Optional free-form preformatted text block (DTS preview, boot logs…).
    #[serde(default)]
    pub lines: Vec<String>,
}

/// One selectable row in a plugin view.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ViewItem {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub selected: bool,
}

/// One action a plugin exposes (UI renders a button / hotkey and sends the
/// plugin action with the same `id`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ViewAction {
    pub id: String,
    #[serde(default)]
    pub label: String,
    /// Single-character hotkey hint for the terminal UI (e.g. "e").
    #[serde(default)]
    pub key: String,
    /// If non-empty the action takes a path input; the UI prefills this value
    /// and sends `{"path": "<edited value>"}` as the action arg.
    #[serde(default)]
    pub input: String,
    /// Ask the user for the input value before sending (even when `input` is
    /// empty). The TUI opens a text prompt; the GUI already shows the field.
    #[serde(default)]
    pub prompt: bool,
}

/// One line chart with one or more series sharing the same unit / x-axis.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Chart {
    pub title: String,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub series: Vec<Series>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Series {
    pub name: String,
    /// Samples, oldest first. Renderers keep the last ~120.
    #[serde(default)]
    pub points: Vec<f64>,
    /// Optional hex colour like "#32ade6"; empty = pick from the rainbow.
    #[serde(default)]
    pub color: String,
}

impl Series {
    pub fn push_capped(&mut self, v: f64, cap: usize) {
        self.points.push(v);
        if self.points.len() > cap {
            let drop = self.points.len() - cap;
            self.points.drain(..drop);
        }
    }
    pub fn last(&self) -> Option<f64> {
        self.points.last().copied()
    }
    pub fn min_max(&self) -> Option<(f64, f64)> {
        let mut it = self.points.iter().copied().filter(|v| v.is_finite());
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v))))
    }
    /// Sparkline blocks for terminals (8 levels), last `width` samples.
    pub fn sparkline(&self, width: usize) -> String {
        let blocks = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let pts: Vec<f64> = self
            .points
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .collect();
        if pts.is_empty() || width == 0 {
            return String::new();
        }
        let start = pts.len().saturating_sub(width);
        let pts = &pts[start..];
        let lo = pts.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = pts.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let span = (hi - lo).max(1e-9);
        pts.iter()
            .map(|v| {
                let idx = (((v - lo) / span) * (blocks.len() - 1) as f64).round() as usize;
                blocks[idx.min(blocks.len() - 1)]
            })
            .collect()
    }
}

impl Chart {
    /// Sparkline of the first series (see `Series::sparkline`).
    pub fn sparkline(&self, width: usize) -> String {
        self.series
            .first()
            .map(|s| s.sparkline(width))
            .unwrap_or_default()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub title: String,
    #[serde(default)]
    pub rows: Vec<Row>,
    #[serde(default)]
    pub meters: Vec<Meter>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub label: String,
    pub value: String,
    /// optional secondary text (e.g. MAC/carrier detail)
    #[serde(default)]
    pub note: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Meter {
    pub label: String,
    pub value: f64,
    pub total: f64,
    #[serde(default)]
    pub unit: String,
    /// text shown on the right; if empty the UI formats value/total/unit
    #[serde(default)]
    pub text: String,
}

impl Meter {
    pub fn default_text(&self) -> String {
        if !self.text.is_empty() {
            self.text.clone()
        } else if self.total > 0.0 {
            format!("{:.1} / {:.1} {}", self.value, self.total, self.unit)
        } else {
            format!("{:.1} {}", self.value, self.unit)
        }
    }
    /// 0.0..=1.0
    pub fn fraction(&self) -> f32 {
        if self.total <= 0.0 {
            0.0
        } else {
            (self.value / self.total).clamp(0.0, 1.0) as f32
        }
    }
}

impl View {
    /// True when the view reports a running plugin task. Accepts both English
    /// and Chinese labels/values (`State`/`状态` row with `running…`/`运行中…`).
    /// Localized text must never be matched by only one language (that once
    /// left the GUI Stop button greyed out in Chinese).
    pub fn is_running_state(&self) -> bool {
        self.sections
            .iter()
            .flat_map(|s| s.rows.iter())
            .find(|r| r.label == "State" || r.label == "状态")
            .map(|r| {
                let v = r.value.to_lowercase();
                v.starts_with("running") || v.contains("运行中")
            })
            .unwrap_or(false)
    }

    /// Plain-text rendering with fixed label column — used by tests and
    /// non-TTY clients.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        if !self.title.is_empty() {
            out.push_str(&self.title);
            out.push('\n');
        }
        for sec in &self.sections {
            out.push_str(&format!("\n[{}]\n", sec.title));
            let w = sec
                .rows
                .iter()
                .map(|r| r.label.chars().count())
                .max()
                .unwrap_or(0);
            for row in &sec.rows {
                out.push_str(&format!("{:w$}  {}", row.label, row.value, w = w));
                if !row.note.is_empty() {
                    out.push_str(&format!("  ({})", row.note));
                }
                out.push('\n');
            }
            for m in &sec.meters {
                out.push_str(&format!(
                    "{:w$}  {}\n",
                    m.label,
                    m.default_text(),
                    w = w.max(m.label.chars().count())
                ));
            }
        }
        if !self.lines.is_empty() {
            out.push('\n');
            for l in &self.lines {
                out.push_str(&crate::ansi::strip_ansi(l));
                out.push('\n');
            }
        }
        if !self.items.is_empty() {
            out.push_str("\n");
            for it in &self.items {
                out.push_str(&format!(
                    "{} {:<24} {}\n",
                    if it.selected { ">" } else { " " },
                    it.label,
                    it.detail
                ));
            }
        }
        if !self.actions.is_empty() {
            out.push('\n');
            for a in &self.actions {
                out.push_str(&format!(
                    "[{}{}] {}\n",
                    a.key.to_uppercase(),
                    if a.key.is_empty() { "" } else { " " },
                    a.label
                ));
            }
        }
        for c in &self.charts {
            out.push_str(&format!("\n{{{}}}", c.title));
            if !c.unit.is_empty() {
                out.push_str(&format!(" [{}]", c.unit));
            }
            out.push('\n');
            for s in &c.series {
                out.push_str(&format!("  {:12} ", s.name));
                out.push_str(&c.sparkline(40));
                if let Some((lo, hi)) = s.min_max() {
                    out.push_str(&format!("  min {lo:.1} max {hi:.1}"));
                }
                if let Some(last) = s.last() {
                    out.push_str(&format!(" last {last:.1}"));
                }
                out.push('\n');
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_view(label: &str, value: &str) -> View {
        View {
            title: "t".into(),
            sections: vec![Section {
                title: "Status".into(),
                rows: vec![Row {
                    label: label.into(),
                    value: value.into(),
                    note: String::new(),
                }],
                meters: vec![],
            }],
            charts: vec![],
            items: vec![],
            actions: vec![],
            lines: vec![],
        }
    }

    #[test]
    fn running_state_matches_english_and_chinese() {
        assert!(state_view("State", "running (00m 07s)").is_running_state());
        assert!(state_view("状态", "运行中 (00m 07s)").is_running_state());
        assert!(!state_view("State", "stopped (00m 07s)").is_running_state());
        assert!(!state_view("状态", "已停止 (00m 07s)").is_running_state());
        assert!(!state_view("状态", "空闲").is_running_state());
        assert!(!state_view("State", "idle").is_running_state());
        assert!(!View::default().is_running_state());
    }

    #[test]
    fn view_roundtrips_via_json() {
        let v = View {
            title: "System Info".into(),
            sections: vec![Section {
                title: "Memory".into(),
                rows: vec![],
                meters: vec![Meter {
                    label: "RAM".into(),
                    value: 1.5,
                    total: 16.0,
                    unit: "GiB".into(),
                    text: String::new(),
                }],
            }],
            charts: vec![],
            items: vec![],
            actions: vec![],
            lines: vec![],
        };
        let s = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<View>(&s).unwrap(), v);
        assert!((v.sections[0].meters[0].fraction() - 0.09375).abs() < 1e-6);
        assert!(v.plain_text().contains("1.5 / 16.0 GiB"));
    }

    #[test]
    fn old_view_json_without_charts_still_parses() {
        let old = r#"{"title":"System Info","sections":[{"title":"Sys","rows":[],"meters":[]}]}"#;
        let v: View = serde_json::from_str(old).unwrap();
        assert!(v.charts.is_empty());
        assert_eq!(v.sections.len(), 1);
    }

    #[test]
    fn charts_roundtrip_and_sparkline() {
        let mut s = Series {
            name: "CPU %".into(),
            points: vec![],
            color: "#32ade6".into(),
        };
        for i in 0..150 {
            s.push_capped(i as f64, 120);
        }
        assert_eq!(s.points.len(), 120);
        assert_eq!(s.last(), Some(149.0));
        assert_eq!(s.min_max(), Some((30.0, 149.0)));
        let c = Chart {
            title: "Usage".into(),
            unit: "%".into(),
            series: vec![s],
        };
        let sp = c.sparkline(20);
        assert_eq!(sp.chars().count(), 20);
        let v = View {
            title: "Stress".into(),
            sections: vec![],
            charts: vec![c],
            items: vec![],
            actions: vec![],
            lines: vec![],
        };
        let js = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<View>(&js).unwrap(), v);
        let text = v.plain_text();
        assert!(text.contains("{Usage} [%]"));
        assert!(text.contains("last 149.0"));
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;

    #[test]
    fn items_and_actions_roundtrip_and_render() {
        let v = View {
            title: "Boot History".into(),
            items: vec![ViewItem {
                id: "-1".into(),
                label: "boot -1".into(),
                detail: "2026-12-20 10:00".into(),
                selected: true,
            }],
            actions: vec![ViewAction {
                id: "export".into(),
                label: "Export DTS".into(),
                key: "e".into(),
                input: "/tmp/x.dts".into(),
                prompt: false,
            }],
            ..View::default()
        };
        let js = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<View>(&js).unwrap(), v);
        let text = v.plain_text();
        assert!(text.contains("> boot -1"));
        assert!(text.contains("[E ] Export DTS"));
    }
}
