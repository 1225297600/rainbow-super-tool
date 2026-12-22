//! Device Tree plugin: reads the live FDT blob (or /proc/device-tree), shows
//! the node tree / properties and exports the whole tree as a `.dts` file.

mod fdt;
mod probe;

use fdt::Tree;
use rainbow_core::paths;
use rainbow_core::plugin::sdk::{serve, Handler};
use rainbow_core::view::{Row, Section, View, ViewAction, ViewItem};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct DeviceTreePlugin {
    tree: Option<Result<Tree, String>>,
    source: String,
    /// True when the tree was reverse-engineered from sysfs/DMI/ACPI (no
    /// kernel device tree on this host) — shown as an explicit warning.
    synthetic: bool,
    default_path: PathBuf,
    selected: usize,
    lang_zh: bool,
    exit: bool,
}

impl DeviceTreePlugin {
    fn new() -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let host = std::env::var("HOSTNAME")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::fs::read_to_string("/etc/hostname")
                    .ok()
                    .map(|s| s.trim().to_string())
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "host".to_string());
        let default_path = paths::data_dir()
            .join("exports")
            .join(format!("{host}-device-tree-{stamp}.dts"));
        let (tree, source, synthetic) = load_tree();
        Self {
            tree: Some(tree),
            source,
            synthetic,
            default_path,
            selected: 0,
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

    fn reload(&mut self) {
        let (tree, source, synthetic) = load_tree();
        self.tree = Some(tree);
        self.source = source;
        self.synthetic = synthetic;
        self.selected = 0;
    }

    fn build_view(&mut self) -> View {
        let title = self.t("Device Tree (DTS)", "设备树（DTS）").to_string();
        let mut view = View {
            title,
            ..View::default()
        };
        let tree = match self.tree.as_ref() {
            Some(Ok(t)) => t,
            Some(Err(e)) => {
                view.sections.push(Section {
                    title: self.t("Overview", "概览").to_string(),
                    rows: vec![Row {
                        label: self.t("Status", "状态").to_string(),
                        value: e.clone(),
                        note: String::new(),
                    }],
                    meters: vec![],
                });
                return view;
            }
            None => return view,
        };
        let (nodes, props) = tree.root.count();
        if self.selected >= tree.root.children.len() {
            self.selected = 0;
        }
        let model = tree
            .root
            .prop("model")
            .unwrap_or("—")
            .trim_matches('"')
            .to_string();
        let compatible = tree
            .root
            .prop("compatible")
            .unwrap_or("—")
            .trim_matches('"')
            .to_string();
        let mut overview_rows = vec![
            Row {
                label: self.t("Source", "数据来源").into(),
                value: self.source.clone(),
                note: String::new(),
            },
            Row {
                label: self.t("Model", "型号").into(),
                value: model,
                note: String::new(),
            },
            Row {
                label: self.t("Compatible", "兼容串").into(),
                value: compatible,
                note: String::new(),
            },
            Row {
                label: self.t("Size", "大小").into(),
                value: if tree.size > 0 {
                    format!("{} bytes", tree.size)
                } else {
                    "—".into()
                },
                note: String::new(),
            },
            Row {
                label: self.t("Nodes", "节点数").into(),
                value: nodes.to_string(),
                note: String::new(),
            },
            Row {
                label: self.t("Properties", "属性数").into(),
                value: props.to_string(),
                note: String::new(),
            },
            Row {
                label: self.t("Default export path", "默认导出路径").into(),
                value: self.default_path.display().to_string(),
                note: String::new(),
            },
        ];
        if self.synthetic {
            overview_rows.insert(
                1,
                Row {
                    label: self.t("Note", "说明").into(),
                    value: self
                        .t(
                            "Reverse-engineered from live hardware (DMI/cmdline/memory/CPU/PCI/ACPI) because this host has no kernel device tree — approximate, not a bootable DTS",
                            "本机没有内核设备树，由当前硬件探测反推（DMI/命令行/内存/CPU/PCI/ACPI），只是近似结构，不能直接用于启动",
                        )
                        .into(),
                    note: String::new(),
                },
            );
        }
        view.sections.push(Section {
            title: self.t("Overview", "概览").to_string(),
            rows: overview_rows,
            meters: vec![],
        });

        // Top-level nodes as a selectable list.
        for (i, c) in tree.root.children.iter().enumerate() {
            let (cn, cp) = c.count();
            let detail = match c.prop("compatible") {
                Some(v) => format!(
                    "{v}  [{cn} {} / {cp} {}]",
                    self.t("nodes", "节点"),
                    self.t("props", "属性")
                ),
                None => format!(
                    "[{cn} {} / {cp} {}]",
                    self.t("nodes", "节点"),
                    self.t("props", "属性")
                ),
            };
            view.items.push(ViewItem {
                id: i.to_string(),
                label: c.name.clone(),
                detail,
                selected: i == self.selected,
            });
        }

        // Selected node properties.
        if let Some(node) = tree.root.children.get(self.selected) {
            let mut rows = vec![Row {
                label: self.t("Path", "路径").into(),
                value: format!("/{}", node.name),
                note: String::new(),
            }];
            for (k, v) in &node.props {
                let shown = if v.chars().count() > 160 {
                    format!("{}…", v.chars().take(160).collect::<String>())
                } else {
                    v.clone()
                };
                rows.push(Row {
                    label: k.clone(),
                    value: shown,
                    note: String::new(),
                });
            }
            if node.children.is_empty() {
                rows.push(Row {
                    label: self.t("Children", "子节点").into(),
                    value: self.t("(none)", "（无）").into(),
                    note: String::new(),
                });
            } else {
                let names: Vec<&str> = node.children.iter().map(|c| c.name.as_str()).collect();
                rows.push(Row {
                    label: self.t("Children", "子节点").into(),
                    value: format!("{} — {}", node.children.len(), names.join(", ")),
                    note: String::new(),
                });
            }
            view.sections.push(Section {
                title: format!("{} /{}", self.t("Selected node", "选中节点"), node.name),
                rows,
                meters: vec![],
            });
        }

        // Preview of the full DTS text (capped; export writes everything).
        let dts = fdt::render_dts(tree);
        let all: Vec<&str> = dts.lines().collect();
        let cap = 240usize;
        view.lines = all.iter().take(cap).map(|s| s.to_string()).collect();
        if all.len() > cap {
            view.lines.push(format!(
                "… ({} {}; {})",
                all.len() - cap,
                self.t("more lines", "行未显示"),
                self.t("export to get the full DTS", "导出可得到完整 DTS")
            ));
        }
        view.actions.push(ViewAction {
            id: "export".into(),
            label: self.t("Export DTS", "导出 DTS").into(),
            key: "e".into(),
            input: self.default_path.display().to_string(),
            prompt: false,
        });
        view.actions.push(ViewAction {
            id: "load".into(),
            label: self.t("Open .dtb file", "打开 .dtb 文件").into(),
            key: "o".into(),
            input: String::new(),
            prompt: true,
        });
        view
    }

    fn action(&mut self, name: &str, arg: &Value) -> Result<Value, String> {
        match name {
            "select" => {
                let id = arg.get("item").and_then(|v| v.as_str()).unwrap_or("");
                let idx: usize = id.parse().map_err(|_| format!("bad item id '{id}'"))?;
                let count = self
                    .tree
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .map(|t| t.root.children.len())
                    .unwrap_or(0);
                if idx < count {
                    self.selected = idx;
                }
                Ok(json!({"selected": self.selected}))
            }
            "export" => {
                let tree = match self.tree.as_ref() {
                    Some(Ok(t)) => t,
                    Some(Err(e)) => return Err(e.clone()),
                    None => return Err("device tree is not loaded".into()),
                };
                let mut path = arg
                    .get("path")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.default_path.clone());
                if path.is_dir() {
                    let fname = self
                        .default_path
                        .file_name()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from("device-tree.dts"));
                    path = path.join(fname);
                }
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("create {}: {e}", parent.display()))?;
                    }
                }
                let text = fdt::render_dts(tree);
                std::fs::write(&path, &text)
                    .map_err(|e| format!("write {}: {e}", path.display()))?;
                let msg = format!(
                    "{} {} ({} {})",
                    self.t("Exported DTS to", "已导出 DTS 到"),
                    path.display(),
                    text.len(),
                    self.t("bytes", "字节")
                );
                Ok(json!({
                    "path": path.display().to_string(),
                    "bytes": text.len(),
                    "message": msg,
                }))
            }
            "reload" => {
                self.reload();
                Ok(json!({"reloaded": true}))
            }
            "load" => {
                let raw = arg
                    .get("path")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                if raw.is_empty() {
                    return Err(self
                        .t("give a .dtb file path", "请给出 .dtb 文件路径")
                        .into());
                }
                let path = PathBuf::from(raw);
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("{} {}: {e}", self.t("read", "读取"), path.display()))?;
                let tree = fdt::parse_fdt(&bytes)?;
                let (n, p) = tree.root.count();
                self.tree = Some(Ok(tree));
                self.source = format!(
                    "{} ({})",
                    path.display(),
                    self.t("reverse-engineered from .dtb file", "由 .dtb 文件反推")
                );
                self.synthetic = false;
                self.selected = 0;
                Ok(json!({
                    "path": path.display().to_string(),
                    "message": format!(
                        "{} {} ({} {} / {} {})",
                        self.t("Loaded DTB", "已载入 DTB"),
                        path.display(),
                        n,
                        self.t("nodes", "节点"),
                        p,
                        self.t("props", "属性")
                    )
                }))
            }
            other => Err(format!(
                "unknown action '{other}' (select|export|reload|load)"
            )),
        }
    }
}

/// Load the device tree: prefer the raw FDT blob, then the live directory tree,
/// and fall back to a sysfs/DMI/ACPI probe on hosts that expose neither
/// (x86/ACPI). Returns `(tree, source description, synthetic)`.
fn load_tree() -> (Result<Tree, String>, String, bool) {
    // Test/dev overrides: point at a fixture FDT blob or live-tree directory.
    if let Ok(p) = std::env::var("RBST_FDT_PATH") {
        let path = PathBuf::from(&p);
        let r = std::fs::read(&path)
            .map_err(|e| format!("read {}: {e}", path.display()))
            .and_then(|b| fdt::parse_fdt(&b));
        return (r, format!("{} (fixture FDT blob)", path.display()), false);
    }
    if let Ok(p) = std::env::var("RBST_DT_DIR") {
        let path = PathBuf::from(&p);
        return (
            fdt::parse_live_tree(&path),
            format!("{} (fixture live tree)", path.display()),
            false,
        );
    }
    let fdt_path = Path::new("/sys/firmware/fdt");
    if let Ok(bytes) = std::fs::read(fdt_path) {
        return (
            fdt::parse_fdt(&bytes),
            "/sys/firmware/fdt (raw FDT blob)".to_string(),
            false,
        );
    }
    for dir in ["/proc/device-tree", "/sys/firmware/devicetree/base"] {
        let p = Path::new(dir);
        if p.is_dir() {
            return (fdt::parse_live_tree(p), format!("{dir} (live tree)"), false);
        }
    }
    // No kernel device tree: synthesize an approximate one from live hardware.
    let tree = probe::probe_system();
    let source = "sysfs/DMI/ACPI probe (reverse-engineered, no kernel device tree)".to_string();
    (Ok(tree), source, true)
}

impl Handler for DeviceTreePlugin {
    fn handle(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "describe" => Ok(json!({
                "protocol": rainbow_core::version::PROTOCOL,
                "id": "device-tree",
                "name": self.t("Device Tree", "设备树"),
                "version": env!("CARGO_PKG_VERSION"),
                "views": ["device-tree"],
                "actions": ["select", "export", "reload", "load"],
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
        let mut p = DeviceTreePlugin::new();
        p.lang_zh = zh;
        print!("{}", p.build_view().plain_text());
        return;
    }
    let mut p = DeviceTreePlugin::new();
    serve(&mut p);
}
