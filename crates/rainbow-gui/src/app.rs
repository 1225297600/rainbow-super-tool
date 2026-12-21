//! The egui App: side nav + central page + bottom audit bar + confirm modal.

use crate::worker::{self, Cmd, Msg};
use eframe::egui::{self, Color32, FontId, RichText, TextFormat};
use rainbow_core::audit;
use rainbow_core::branding;
use rainbow_core::confirm::{self, Requirement};
use rainbow_core::i18n::{self, t};
use rainbow_core::plugin::{manager, IndexEntry};
use rainbow_core::settings;
use rainbow_core::update;
use rainbow_core::version as ver;
use rainbow_core::view::{Chart, View};
use std::sync::mpsc::{Receiver, Sender};

#[derive(Clone, PartialEq)]
enum Page {
    Plugin(String),
    Plugins,
    Update,
    Logs,
    About,
}

enum Pending {
    InstallPlugin(String),
    UninstallPlugin(String),
    DownloadUpdate,
    ApplyUpdate,
    StressStart {
        targets: Vec<String>,
        intensity: u32,
        duration_s: u64,
    },
}

struct ConfirmState {
    action: &'static str,
    target: String,
    req: Requirement,
    message: String,
    input: String,
    pending: Pending,
}

pub struct App {
    page: Page,
    tx: Sender<Cmd>,
    rx: Receiver<Msg>,
    view: Option<View>,
    view_error: Option<String>,
    plugins: Vec<manager::InstalledPlugin>,
    index: Option<Result<Vec<IndexEntry>, String>>,
    index_requested: bool,
    logs: Vec<audit::Entry>,
    status: String,
    status_error: bool,
    update_state: Option<Result<update::Check, String>>,
    update_download: Option<Result<String, String>>,
    confirm: Option<ConfirmState>,
    refresh_ms: u64,
    paused: bool,
    sysinfo_install_requested: bool,
    titled_zh: bool,
    view_plugin: String,
    stress_targets: Vec<String>,
    stress_intensity: u32,
    stress_duration: u64,
    restart_notice: Option<String>,
}

impl App {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let s = settings::load();
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<Cmd>();
        let (msg_tx, msg_rx) = std::sync::mpsc::channel::<Msg>();
        worker::spawn(cmd_rx, msg_tx, s.clone());
        let _ = cmd_tx.send(Cmd::RefreshPlugins);
        let _ = cmd_tx.send(Cmd::ReloadLogs);
        let (initial_page, initial_plugin) = match std::env::var("RBST_PAGE").ok().as_deref() {
            Some("plugins") => (Page::Plugins, String::new()),
            Some("update") => (Page::Update, String::new()),
            Some("logs") => (Page::Logs, String::new()),
            Some("about") => (Page::About, String::new()),
            Some("stress") => (
                Page::Plugin("stress-test".into()),
                "stress-test".to_string(),
            ),
            Some("sysinfo") | Some("system-info") => (
                Page::Plugin("system-info".into()),
                "system-info".to_string(),
            ),
            _ => (Page::Plugins, String::new()),
        };
        if !initial_plugin.is_empty() {
            let _ = cmd_tx.send(Cmd::Subscribe(Some(initial_plugin.clone())));
        }
        Self {
            page: initial_page,
            tx: cmd_tx,
            rx: msg_rx,
            view: None,
            view_error: None,
            plugins: manager::installed(),
            index: None,
            index_requested: false,
            logs: audit::tail(200),
            status: t("Ready", "就绪").to_string(),
            status_error: false,
            update_state: None,
            update_download: None,
            confirm: None,
            refresh_ms: s.refresh(),
            paused: false,
            sysinfo_install_requested: false,
            titled_zh: i18n::is_zh(),
            view_plugin: initial_plugin,
            stress_targets: vec!["cpu".into()],
            stress_intensity: 30,
            stress_duration: 60,
            restart_notice: None,
        }
    }

    fn set_status(&mut self, msg: impl Into<String>, err: bool) {
        self.status = msg.into();
        self.status_error = err;
    }

    fn drain(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::View(r) => match r {
                    Ok(v) => {
                        self.view = Some(v);
                        self.view_error = None;
                    }
                    Err(e) => self.view_error = Some(e),
                },
                Msg::Plugins(p) => {
                    self.plugins = p;
                    self.sysinfo_install_requested = false;
                }
                Msg::Index(r) => {
                    self.index_requested = false;
                    self.index = Some(r);
                }
                Msg::Logs(l) => self.logs = l,
                Msg::Installed(id) => {
                    self.set_status(
                        format!(
                            "{} {} ({})",
                            t("Installed:", "已安装："),
                            id,
                            t("reloading index", "刷新索引")
                        ),
                        false,
                    );
                    self.index_requested = true;
                    self.tx.send(Cmd::RefreshIndex).ok();
                    if matches!(self.page, Page::Plugin(_)) && !self.view_plugin.is_empty() {
                        let id = self.view_plugin.clone();
                        self.tx.send(Cmd::Subscribe(Some(id))).ok();
                    }
                }
                Msg::Uninstalled(id) => {
                    self.set_status(format!("{} {}", t("Uninstalled:", "已卸载："), id), false);
                    self.view = None;
                    self.view_error = None;
                    self.paused = false;
                    self.plugins = manager::installed();
                    let was_viewing = matches!(&self.page, Page::Plugin(p) if *p == id);
                    if was_viewing {
                        self.view_plugin.clear();
                        self.page = Page::Plugins;
                    }
                    self.restart_notice = Some(format!(
                        "{}\n{}",
                        format!(
                            "{} {} {}",
                            t("Plugin", "插件"),
                            id,
                            t("has been uninstalled.", "已卸载。")
                        ),
                        t(
                            "Please restart the program for the change to take full effect.",
                            "请重启程序，卸载才会完全生效。"
                        )
                    ));
                }
                Msg::ActionResult { name, result } => match (name.as_str(), result) {
                    ("start", Ok(_)) => self.set_status(
                        t("Stress test started", "压力测试已启动").to_string(),
                        false,
                    ),
                    ("stop", Ok(_)) => self.set_status(
                        t("Stress test stopped", "压力测试已停止").to_string(),
                        false,
                    ),
                    (_, Err(e)) => self.set_status(e, true),
                    _ => {}
                },
                Msg::UpdateChecked(r) => self.update_state = Some(r),
                Msg::UpdateDownloaded(r) => {
                    self.set_status(
                        match &r {
                            Ok(p) => format!("{} {p}", t("Downloaded:", "已下载：")),
                            Err(e) => e.clone(),
                        },
                        r.is_err(),
                    );
                    self.update_download = Some(r);
                }
                Msg::Error(e) => self.set_status(e, true),
            }
        }
        // Fix: Msg::Index carries the payload — handled below by re-matching is
        // not possible after the fact, so we store it in `drain_index`.
    }

    fn request_index(&mut self) {
        if !self.index_requested {
            self.index_requested = true;
            let _ = self.tx.send(Cmd::RefreshIndex);
        }
    }

    fn open_confirm(
        &mut self,
        action: &'static str,
        target: &str,
        message: String,
        pending: Pending,
    ) {
        let req = confirm::requirement(action, target);
        self.confirm = Some(ConfirmState {
            action,
            target: target.to_string(),
            req,
            message,
            input: String::new(),
            pending,
        });
    }

    fn run_pending(&mut self, c: ConfirmState) {
        match c.pending {
            Pending::InstallPlugin(id) => {
                self.tx.send(Cmd::InstallPlugin(id)).ok();
                self.set_status(t("Installing plugin…", "正在安装插件…").to_string(), false);
            }
            Pending::UninstallPlugin(id) => {
                self.tx.send(Cmd::UninstallPlugin(id)).ok();
                self.set_status(
                    t("Uninstalling plugin…", "正在卸载插件…").to_string(),
                    false,
                );
            }
            Pending::DownloadUpdate => {
                self.tx.send(Cmd::DownloadUpdate).ok();
                self.set_status(t("Downloading update…", "正在下载更新…").to_string(), false);
            }
            Pending::ApplyUpdate => {
                let dir = rainbow_core::paths::downloads_dir();
                let newest = std::fs::read_dir(&dir).ok().and_then(|rd| {
                    rd.flatten()
                        .max_by_key(|e| e.metadata().ok().and_then(|m| m.modified().ok()))
                        .map(|e| e.path())
                });
                match newest {
                    Some(p) => match update::install(&p, "gui") {
                        Ok(m) => self.set_status(m, false),
                        Err(e) => self.set_status(e, true),
                    },
                    None => self.set_status(
                        t("nothing downloaded yet", "还没有下载过安装包").to_string(),
                        true,
                    ),
                }
            }
            Pending::StressStart {
                targets,
                intensity,
                duration_s,
            } => {
                self.tx
                    .send(Cmd::PluginAction {
                        id: "stress-test".into(),
                        name: "start".into(),
                        arg: serde_json::json!({
                            "targets": targets,
                            "intensity": intensity,
                            "duration_s": duration_s
                        }),
                    })
                    .ok();
                self.set_status(
                    t("Starting stress test…", "正在启动压力测试…").to_string(),
                    false,
                );
            }
        }
    }

    fn open_plugin_view(&mut self, id: &str) {
        self.view_plugin = id.to_string();
        self.page = Page::Plugin(id.to_string());
        self.view = None;
        self.view_error = None;
        self.paused = false;
        self.tx.send(Cmd::Subscribe(Some(id.to_string()))).ok();
    }

    fn tick(&mut self, ctx: &egui::Context) {
        self.drain();
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        if self.titled_zh != i18n::is_zh() {
            self.titled_zh = i18n::is_zh();
            let title = if i18n::is_zh() {
                format!("{} v{} — 彩虹超级工具箱", ver::APP_NAME, ver::VERSION)
            } else {
                format!("{} v{} — Rainbow Super Tool", ver::APP_NAME, ver::VERSION)
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(format!("{}", ver::APP_NAME));
                ui.label(RichText::new(format!("v{}", ver::VERSION)).weak());
                ui.separator();
                ui.selectable_value(&mut self.page, Page::Plugins, t("Plugins", "插件"));
                ui.selectable_value(&mut self.page, Page::Update, t("Update", "更新"));
                ui.selectable_value(&mut self.page, Page::Logs, t("Operation Log", "操作日志"));
                ui.selectable_value(&mut self.page, Page::About, t("About", "关于"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let zh = i18n::is_zh();
                    if ui.selectable_label(zh, "中文").clicked() && !zh {
                        i18n::set_zh(true);
                    }
                    if ui.selectable_label(!zh, "English").clicked() && zh {
                        i18n::set_zh(false);
                    }
                });
            });
        });
    }

    fn bottom_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("bottom")
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let col = if self.status_error {
                        Color32::from_rgb(0xff, 0x45, 0x3a)
                    } else {
                        Color32::from_rgb(0x34, 0xc7, 0x59)
                    };
                    ui.label(RichText::new(&self.status).color(col));
                });
                let recent: Vec<String> = self
                    .logs
                    .iter()
                    .rev()
                    .take(3)
                    .map(audit::format_line)
                    .collect();
                for line in recent.into_iter().rev() {
                    ui.label(RichText::new(line).weak().monospace().size(11.0));
                }
            });
    }

    fn view_page(&mut self, ui: &mut egui::Ui) {
        let plugin_id = self.view_plugin.clone();
        let installed = self.plugins.iter().any(|p| p.manifest.id == plugin_id);
        ui.horizontal(|ui| {
            let title = self
                .view
                .as_ref()
                .map(|v| v.title.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| plugin_id.clone());
            ui.heading(title);
            if plugin_id != "stress-test" {
                ui.separator();
                let mut ms = self.refresh_ms;
                egui::ComboBox::from_id_salt("refresh_ms")
                    .selected_text(format!("{:.1}s", ms as f64 / 1000.0))
                    .show_ui(ui, |ui| {
                        for v in [500u64, 1000, 2000, 5000] {
                            ui.selectable_value(&mut ms, v, format!("{:.1}s", v as f64 / 1000.0));
                        }
                    });
                if ms != self.refresh_ms {
                    self.refresh_ms = ms;
                    self.tx.send(Cmd::SetRefreshMs(ms)).ok();
                }
                ui.label(t("refresh", "刷新间隔"));
                if ui
                    .button(if self.paused {
                        t("Resume", "继续")
                    } else {
                        t("Pause", "暂停")
                    })
                    .clicked()
                {
                    self.paused = !self.paused;
                    let sub = if self.paused {
                        None
                    } else {
                        Some(plugin_id.clone())
                    };
                    self.tx.send(Cmd::Subscribe(sub)).ok();
                }
                if ui.button(t("Refresh now", "立即刷新")).clicked() && !self.paused {
                    self.tx.send(Cmd::PollNow).ok();
                }
            }
        });
        ui.separator();
        if !installed {
            ui.label(format!(
                "{} '{}' {}",
                t("Plugin", "插件"),
                plugin_id,
                t("is not installed.", "未安装。")
            ));
            if ui
                .button(format!(
                    "{} {} {}",
                    t("Install", "从索引安装"),
                    plugin_id,
                    t("from index", "")
                ))
                .clicked()
            {
                let pid = plugin_id.clone();
                self.open_confirm(
                    "plugin.install",
                    &pid,
                    format!(
                        "{} {}?",
                        t(
                            "Install plugin from the plugin index:",
                            "从插件索引安装插件？"
                        ),
                        pid
                    ),
                    Pending::InstallPlugin(plugin_id.clone()),
                );
            }
            self.request_index();
            return;
        }
        if plugin_id == "stress-test" {
            self.stress_bar(ui);
            ui.separator();
        }
        if let Some(err) = &self.view_error {
            ui.colored_label(Color32::from_rgb(0xff, 0x45, 0x3a), err);
            return;
        }
        let Some(view) = self.view.clone() else {
            ui.label(t("Collecting…", "正在采集…"));
            return;
        };
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for sec in &view.sections {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.label(
                            RichText::new(&sec.title)
                                .strong()
                                .size(15.0)
                                .color(Color32::from_rgb(0xff, 0x95, 0x00)),
                        );
                        egui::Grid::new(format!("grid-{}", sec.title))
                            .num_columns(2)
                            .spacing([24.0, 4.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for row in &sec.rows {
                                    ui.label(
                                        RichText::new(&row.label)
                                            .color(Color32::from_rgb(0x34, 0xc7, 0x59)),
                                    );
                                    ui.vertical(|ui| {
                                        ui.label(&row.value);
                                        if !row.note.is_empty() {
                                            ui.label(RichText::new(&row.note).weak().size(11.0));
                                        }
                                    });
                                    ui.end_row();
                                }
                                for m in &sec.meters {
                                    ui.label(
                                        RichText::new(&m.label)
                                            .color(Color32::from_rgb(0x34, 0xc7, 0x59)),
                                    );
                                    ui.horizontal(|ui| {
                                        let frac = m.fraction();
                                        let col = if frac > 0.9 {
                                            Color32::from_rgb(0xff, 0x2d, 0x55)
                                        } else if frac > 0.75 {
                                            Color32::from_rgb(0xff, 0x95, 0x00)
                                        } else {
                                            Color32::from_rgb(0x34, 0xc7, 0x59)
                                        };
                                        let (rect, _) = ui.allocate_exact_size(
                                            egui::vec2(220.0, 14.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            rect,
                                            3.0,
                                            Color32::from_rgb(40, 40, 50),
                                        );
                                        let mut fill = rect;
                                        fill.set_width(rect.width() * frac);
                                        ui.painter().rect_filled(fill, 3.0, col);
                                        ui.label(m.default_text());
                                    });
                                    ui.end_row();
                                }
                            });
                    });
                    ui.add_space(6.0);
                }
                for ch in &view.charts {
                    draw_chart(ui, ch);
                    ui.add_space(6.0);
                }
            });
    }

    fn stress_bar(&mut self, ui: &mut egui::Ui) {
        let running = self
            .view
            .as_ref()
            .and_then(|v| {
                v.sections
                    .iter()
                    .flat_map(|s| s.rows.iter())
                    .find(|r| r.label == "State")
            })
            .map(|r| r.value.starts_with("running"))
            .unwrap_or(false);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(RichText::new(t("Load targets", "加压目标")).strong());
            ui.horizontal(|ui| {
                for (id, label) in [
                    ("cpu", t("CPU", "CPU")),
                    ("gpu", t("GPU", "GPU")),
                    ("disk", t("Disk", "磁盘")),
                    ("mem", t("Memory", "内存")),
                ] {
                    let mut on = self.stress_targets.iter().any(|x| x == id);
                    if ui.checkbox(&mut on, label).changed() {
                        if on {
                            if !self.stress_targets.iter().any(|x| x == id) {
                                self.stress_targets.push(id.to_string());
                            }
                        } else {
                            self.stress_targets.retain(|x| x != id);
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(t("Intensity", "强度"));
                ui.add(egui::Slider::new(&mut self.stress_intensity, 10..=100).suffix("%"));
                ui.separator();
                ui.label(t("Duration", "时长"));
                for (secs, label) in [
                    (30u64, "30s".to_string()),
                    (60, "60s".to_string()),
                    (120, "120s".to_string()),
                    (300, "300s".to_string()),
                    (0, t("unlimited", "不限").to_string()),
                ] {
                    ui.selectable_value(&mut self.stress_duration, secs, label);
                }
            });
            ui.horizontal(|ui| {
                let can_start = !self.stress_targets.is_empty() && !running;
                if ui
                    .add_enabled(
                        can_start,
                        egui::Button::new(t("Start stress test", "开始压力测试")),
                    )
                    .clicked()
                {
                    let targets = self.stress_targets.clone();
                    let intensity = self.stress_intensity;
                    let duration_s = self.stress_duration;
                    let msg = format!(
                        "{}: {} · {}% · {}\n{}",
                        t("Start stress test", "启动压力测试"),
                        targets.join(", "),
                        intensity,
                        if duration_s == 0 {
                            t("unlimited", "不限").to_string()
                        } else {
                            format!("{duration_s}s")
                        },
                        t(
                            "This loads the machine (CPU / memory / disk / GPU). Start gently, one level at a time.",
                            "这会为机器加压（CPU / 内存 / 磁盘 / GPU），请从低强度开始一档档抬。"
                        )
                    );
                    self.open_confirm(
                        "stress.start",
                        "stress-test",
                        msg,
                        Pending::StressStart {
                            targets,
                            intensity,
                            duration_s,
                        },
                    );
                }
                if ui
                    .add_enabled(
                        running,
                        egui::Button::new(t("Stop", "停止")),
                    )
                    .clicked()
                {
                    self.tx
                        .send(Cmd::PluginAction {
                            id: "stress-test".into(),
                            name: "stop".into(),
                            arg: serde_json::json!({}),
                        })
                        .ok();
                }
                if self.stress_targets.is_empty() {
                    ui.label(
                        RichText::new(t("pick at least one target", "请至少勾选一项"))
                            .color(Color32::from_rgb(0xff, 0x95, 0x00)),
                    );
                }
            });
        });
    }

    fn plugins_page(&mut self, ui: &mut egui::Ui) {
        ui.heading(t("Plugins", "插件管理"));
        ui.label(RichText::new(t(
            "Core ships with no built-in features; everything else comes from plugins. system-info is the bundled default plugin.",
            "核心不内置任何功能，功能都来自插件；system-info 是随安装包附带的默认插件。",
        ))
        .weak()
        .size(12.0));
        ui.add_space(6.0);
        ui.label(RichText::new(t("Installed", "已安装")).strong());
        if self.plugins.is_empty() {
            ui.label(t("No plugins installed.", "尚未安装任何插件。"));
        }
        let installed: Vec<_> = self.plugins.clone();
        for p in &installed {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(&p.manifest.id);
                    ui.label(format!("v{}", p.manifest.version));
                    if p.manifest.default {
                        ui.label(RichText::new(t("default", "默认")).weak());
                    }
                    ui.label("—");
                    ui.label(&p.manifest.description);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(t("Uninstall", "卸载")).clicked() {
                            let id = p.manifest.id.clone();
                            self.open_confirm(
                                "plugin.uninstall",
                                &id,
                                format!(
                                    "{} '{}'\n{}",
                                    t("Uninstall plugin", "卸载插件"),
                                    id,
                                    t(
                                        "This deletes its directory under the data dir and cannot be undone.",
                                        "这会删除数据目录下的插件目录，不可撤销。"
                                    )
                                ),
                                Pending::UninstallPlugin(id.clone()),
                            );
                        }
                        if ui.button(t("Open", "打开")).clicked() {
                            let id = p.manifest.id.clone();
                            self.open_plugin_view(&id);
                        }
                    });
                });
                ui.label(RichText::new(p.dir.display().to_string()).weak().size(11.0));
            });
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("Available in index", "索引中可安装")).strong());
            if ui.button(t("Refresh index", "刷新索引")).clicked() {
                self.index_requested = false;
                self.request_index();
            }
        });
        self.request_index();
        match &self.index {
            None => {
                ui.label(t("Loading plugin index…", "正在加载插件索引…"));
            }
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(0xff, 0x45, 0x3a), e);
            }
            Some(Ok(entries)) => {
                let entries: Vec<IndexEntry> = entries.clone();
                for e in entries.iter().filter(|e| e.matches_this_platform()) {
                    let is_installed = installed.iter().any(|p| p.manifest.id == e.id);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong(&e.id);
                            ui.label(format!("v{}", e.version));
                            ui.label(&e.name);
                            ui.label(RichText::new(&e.description).weak());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if is_installed {
                                        ui.label(
                                            RichText::new(t("installed", "已安装"))
                                                .color(Color32::from_rgb(0x34, 0xc7, 0x59)),
                                        );
                                    } else if ui.button(t("Install", "安装")).clicked() {
                                        let id = e.id.clone();
                                        self.open_confirm(
                                            "plugin.install",
                                            &id,
                                            format!(
                                                "{} '{}' v{} ({})?",
                                                t("Install plugin", "安装插件"),
                                                id,
                                                e.version,
                                                t(
                                                    "downloaded from the index and sha256-verified",
                                                    "从索引下载并校验 sha256"
                                                )
                                            ),
                                            Pending::InstallPlugin(id.clone()),
                                        );
                                    }
                                },
                            );
                        });
                    });
                }
            }
        }
    }

    fn update_page(&mut self, ui: &mut egui::Ui) {
        ui.heading(t("Update", "更新"));
        ui.label(format!(
            "{} {} v{}",
            t("Current version:", "当前版本："),
            ver::APP_NAME,
            ver::VERSION
        ));
        ui.label(
            RichText::new(format!(
                "{}: {}",
                t("Feed", "更新源"),
                settings::load().update_url()
            ))
            .weak()
            .size(11.0),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(t("Check for updates", "检查更新")).clicked() {
                self.tx.send(Cmd::CheckUpdate).ok();
                self.set_status(t("Checking for updates…", "正在检查更新…").to_string(), false);
            }
            if ui.button(t("Download update", "下载更新")).clicked() {
                self.open_confirm(
                    "update.download",
                    "latest",
                    t(
                        "Download the latest installer for this platform into the cache directory?",
                        "下载最新安装包到缓存目录？",
                    )
                    .to_string(),
                    Pending::DownloadUpdate,
                );
            }
            if ui.button(t("Apply update (reserved)", "应用更新（预留）")).clicked() {
                self.open_confirm(
                    "update.install",
                    "latest",
                    t(
                        "Apply update is reserved for a future release. Confirm to inspect the downloaded installer.",
                        "应用更新为预留接口，v0.1 只查看已下载的安装包。",
                    )
                    .to_string(),
                    Pending::ApplyUpdate,
                );
            }
        });
        ui.separator();
        match &self.update_state {
            None => {
                ui.label(t("Press “Check for updates”.", "点击「检查更新」。"));
            }
            Some(Err(e)) => {
                ui.colored_label(
                    Color32::from_rgb(0xff, 0x45, 0x3a),
                    format!("{}: {e}", t("check failed", "检查失败")),
                );
            }
            Some(Ok(update::Check::UpToDate { current, latest })) => {
                ui.colored_label(
                    Color32::from_rgb(0x34, 0xc7, 0x59),
                    format!(
                        "{} {current} ({})",
                        t("Up to date:", "已是最新版本："),
                        latest
                    ),
                );
            }
            Some(Ok(update::Check::Available(info))) => {
                ui.label(
                    RichText::new(format!("{} → {}", ver::VERSION, info.version))
                        .strong()
                        .size(16.0),
                );
                if !info.notes.is_empty() {
                    ui.label(t("Release notes", "更新说明"));
                    ui.label(&info.notes);
                }
                for a in &info.assets {
                    let mine = a.platform == rainbow_core::util::platform_tag();
                    ui.label(format!(
                        "{} {} ({}){}",
                        if mine { "▶" } else { "·" },
                        a.name,
                        a.platform,
                        if mine {
                            format!(" — {} {}", t("this platform", "本平台"), a.url)
                        } else {
                            String::new()
                        }
                    ));
                }
            }
        }
        if let Some(Ok(p)) = &self.update_download {
            ui.add_space(6.0);
            ui.label(format!("{} {p}", t("Downloaded to:", "已下载到：")));
        }
    }

    fn logs_page(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(t("Operation Log", "操作日志"));
            if ui.button(t("Refresh", "刷新")).clicked() {
                self.tx.send(Cmd::ReloadLogs).ok();
            }
            ui.label(
                RichText::new(rainbow_core::paths::logs_dir().display().to_string())
                    .weak()
                    .size(11.0),
            );
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for e in self.logs.iter().rev() {
                    let col = match e.result.as_str() {
                        "ok" => Color32::from_rgb(0x34, 0xc7, 0x59),
                        "error" | "refused" => Color32::from_rgb(0xff, 0x45, 0x3a),
                        "cancelled" | "reserved" => Color32::from_rgb(0xff, 0x95, 0x00),
                        _ => ui.visuals().text_color(),
                    };
                    ui.label(
                        RichText::new(audit::format_line(e))
                            .monospace()
                            .size(12.0)
                            .color(col),
                    );
                }
                if self.logs.is_empty() {
                    ui.label(t("(no log entries yet)", "（暂无日志）"));
                }
            });
    }

    fn about_page(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            // Rainbow logo — only on "special" surfaces such as About/version.
            let mut job = egui::text::LayoutJob::default();
            for (r, line) in branding::LOGO.lines().enumerate() {
                for (c, ch) in line.chars().enumerate() {
                    let color = if ch == ' ' {
                        Color32::TRANSPARENT
                    } else {
                        let (rr, gg, bb) = branding::PALETTE[(r + c) % 7];
                        Color32::from_rgb(rr, gg, bb)
                    };
                    let fmt = TextFormat {
                        font_id: FontId::monospace(18.0),
                        color,
                        ..Default::default()
                    };
                    job.append(&ch.to_string(), 0.0, fmt);
                }
                let fmt = TextFormat {
                    font_id: FontId::monospace(18.0),
                    color: Color32::TRANSPARENT,
                    ..Default::default()
                };
                job.append("\n", 0.0, fmt);
            }
            ui.label(job);
            ui.add_space(8.0);
            ui.heading(format!("{} v{}", ver::APP_NAME, ver::VERSION));
            ui.label(format!("{}: {}", t("Author", "作者"), ver::AUTHOR));
            ui.label(format!("{}: {}", t("Repository", "仓库"), ver::REPO_URL));
            ui.label(format!(
                "{}: {}",
                t("Data directory", "数据目录"),
                rainbow_core::paths::data_dir().display()
            ));
            ui.label(format!(
                "{}: {}",
                t("Language", "语言"),
                if i18n::is_zh() {
                    "中文 (toggle top-right / RBST_LANG=zh)"
                } else {
                    "English (toggle top-right / RBST_LANG=zh)"
                }
            ));
            ui.label(RichText::new(t(
                "A GUI + CLI toolbox with external-process plugins (stdio JSON-RPC). The CLI (rbt) runs and installs without the GUI.",
                "GUI + CLI 工具箱，插件为外部进程（stdio JSON-RPC）。命令行 rbt 可独立安装运行，不依赖 GUI。",
            ))
            .weak());
        });
    }

    fn restart_modal(&mut self, ctx: &egui::Context) {
        let Some(msg) = self.restart_notice.clone() else {
            return;
        };
        let mut close = false;
        egui::Window::new(t("Restart required", "需要重启"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(msg.as_str());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(t("OK", "好")).clicked() {
                        close = true;
                    }
                });
            });
        if close {
            self.restart_notice = None;
        }
    }

    fn confirm_modal(&mut self, ctx: &egui::Context) {
        if self.confirm.is_none() {
            return;
        }
        let mut close: Option<bool> = None; // Some(true)=confirmed
        egui::Window::new(t("Confirm", "确认操作"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let c = self.confirm.as_mut().unwrap();
                ui.label(&c.message);
                ui.add_space(6.0);
                match &c.req {
                    Requirement::Simple => {
                        ui.horizontal(|ui| {
                            if ui.button(t("Confirm", "确认")).clicked() {
                                close = Some(true);
                            }
                            if ui.button(t("Cancel", "取消")).clicked() {
                                close = Some(false);
                            }
                        });
                    }
                    Requirement::Typed(tok) => {
                        ui.colored_label(
                            Color32::from_rgb(0xff, 0x95, 0x00),
                            format!("{}:", t("Type this token to confirm", "请输入确认词以继续")),
                        );
                        ui.label(RichText::new(format!("[{tok}]")).strong().monospace());
                        ui.add(egui::TextEdit::singleline(&mut c.input).desired_width(240.0));
                        let ok = c.input == *tok;
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(ok, egui::Button::new(t("Confirm", "确认")))
                                .clicked()
                            {
                                close = Some(true);
                            }
                            if ui.button(t("Cancel", "取消")).clicked() {
                                close = Some(false);
                            }
                        });
                    }
                    Requirement::None => {
                        if ui.button(t("OK", "好")).clicked() {
                            close = Some(true);
                        }
                    }
                }
            });
        match close {
            Some(true) => {
                let c = self.confirm.take().unwrap();
                self.run_pending(c);
            }
            Some(false) => {
                let c = self.confirm.take().unwrap();
                audit::log(
                    "gui",
                    c.action,
                    &c.target,
                    "cancelled",
                    "user cancelled at prompt",
                );
                self.set_status(t("Cancelled", "已取消").to_string(), false);
            }
            None => {}
        }
    }
}

fn parse_hex_color(s: &str, fallback: Color32) -> Color32 {
    if s.len() == 7 && s.starts_with('#') {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[1..3], 16),
            u8::from_str_radix(&s[3..5], 16),
            u8::from_str_radix(&s[5..7], 16),
        ) {
            return Color32::from_rgb(r, g, b);
        }
    }
    fallback
}

fn draw_chart(ui: &mut egui::Ui, chart: &Chart) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(&chart.title)
                    .strong()
                    .size(15.0)
                    .color(Color32::from_rgb(0xff, 0x95, 0x00)),
            );
            if !chart.unit.is_empty() {
                ui.label(RichText::new(format!("[{}]", chart.unit)).weak());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for s in chart.series.iter().rev() {
                    let col = parse_hex_color(&s.color, Color32::from_rgb(0x32, 0xad, 0xe6));
                    let last = s.points.last().copied().unwrap_or(f64::NAN);
                    let text = if last.is_finite() {
                        format!("● {} {:.1}", s.name, last)
                    } else {
                        format!("● {}", s.name)
                    };
                    ui.label(RichText::new(text).color(col).size(12.0));
                }
            });
        });
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for s in &chart.series {
            for &p in &s.points {
                if p.is_finite() {
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
            }
        }
        if !lo.is_finite() || !hi.is_finite() {
            ui.label(RichText::new(t("no samples yet", "暂无采样")).weak());
            return;
        }
        if (hi - lo).abs() < 1e-9 {
            let pad = if hi.abs() < 1.0 { 1.0 } else { hi.abs() * 0.1 };
            lo -= pad;
            hi += pad;
        }
        let span = hi - lo;
        let width = ui.available_width().clamp(240.0, 760.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 130.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4.0, Color32::from_rgb(24, 26, 32));
        for i in 0..=2 {
            let frac = i as f32 / 2.0;
            let y = rect.bottom() - frac * rect.height();
            p.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                egui::Stroke::new(1.0_f32, Color32::from_rgb(44, 48, 58)),
            );
        }
        p.text(
            egui::pos2(rect.left() + 4.0, rect.top() + 8.0),
            egui::Align2::LEFT_CENTER,
            format!("{hi:.1}"),
            FontId::monospace(10.0),
            Color32::from_rgb(120, 126, 140),
        );
        p.text(
            egui::pos2(rect.left() + 4.0, rect.bottom() - 8.0),
            egui::Align2::LEFT_CENTER,
            format!("{lo:.1}"),
            FontId::monospace(10.0),
            Color32::from_rgb(120, 126, 140),
        );
        let n = chart
            .series
            .iter()
            .map(|s| s.points.len())
            .max()
            .unwrap_or(0);
        let x_at = |i: usize| -> f32 {
            if n > 1 {
                rect.left() + rect.width() * i as f32 / (n as f32 - 1.0)
            } else {
                rect.right()
            }
        };
        let y_at = |v: f64| -> f32 {
            let frac = ((v - lo) / span) as f32;
            (rect.bottom() - 4.0 - frac * (rect.height() - 8.0)).clamp(rect.top(), rect.bottom())
        };
        for s in &chart.series {
            if s.points.len() < 2 {
                continue;
            }
            let col = parse_hex_color(&s.color, Color32::from_rgb(0x32, 0xad, 0xe6));
            let pts: Vec<egui::Pos2> = s
                .points
                .iter()
                .enumerate()
                .map(|(i, &v)| egui::pos2(x_at(i), y_at(v)))
                .collect();
            p.add(egui::Shape::line(pts, egui::Stroke::new(1.6_f32, col)));
            let last = *s.points.last().unwrap();
            p.circle_filled(egui::pos2(x_at(s.points.len() - 1), y_at(last)), 3.0, col);
        }
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
        self.top_bar(ctx);
        self.bottom_bar(ctx);
        egui::CentralPanel::default().show(ctx, |ui| match self.page.clone() {
            Page::Plugin(_) => self.view_page(ui),
            Page::Plugins => self.plugins_page(ui),
            Page::Update => self.update_page(ui),
            Page::Logs => self.logs_page(ui),
            Page::About => self.about_page(ui),
        });
        self.confirm_modal(ctx);
        self.restart_modal(ctx);
    }
}
