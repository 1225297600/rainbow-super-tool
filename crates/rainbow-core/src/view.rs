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
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        };
        let s = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<View>(&s).unwrap(), v);
        assert!((v.sections[0].meters[0].fraction() - 0.09375).abs() < 1e-6);
        assert!(v.plain_text().contains("1.5 / 16.0 GiB"));
    }
}
