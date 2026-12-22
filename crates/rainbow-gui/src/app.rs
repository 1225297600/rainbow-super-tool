//! The egui App: main window (Plugins / Update / Operation Log / About) plus
//! one native plugin window per opened plugin, a bottom audit bar and confirm
//! modals.

use crate::worker::{self, Cmd, Msg};
use eframe::egui::{self, Color32, FontId, RichText, TextFormat};
use rainbow_core::audit;
use rainbow_core::branding;
use rainbow_core::confirm::{self, Requirement};
use rainbow_core::i18n::{self, t};
use rainbow_core::plugin::{index as pindex, manager, IndexEntry};
use rainbow_core::settings;
use rainbow_core::update;
use rainbow_core::version as ver;
use rainbow_core::view::{Chart, View};
use std::sync::mpsc::{Receiver, Sender};

#[derive(Clone, PartialEq)]
enum Page {
    Plugins,
    Update,
    Logs,
    About,
}

enum Pending {
    InstallPlugin(String),
    InstallPluginFile(String),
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
    /// Which viewport shows the modal: `None` = main window, `Some(id)` = plugin window.
    window: Option<String>,
}

/// One opened plugin, rendered in its own native window.
struct PluginWindow {
    id: String,
    view: Option<View>,
    error: Option<String>,
    paused: bool,
    /// Path / text input for generic plugin actions that declare `input`.
    action_input: String,
    /// Last generic action result message.
    message: String,
    stress_targets: Vec<String>,
    stress_intensity: u32,
    stress_duration: u64,
}

impl PluginWindow {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            view: None,
            error: None,
            paused: false,
            action_input: String::new(),
            message: String::new(),
            stress_targets: vec!["cpu".into()],
            stress_intensity: 30,
            stress_duration: 60,
        }
    }
}

/// UI actions collected inside a plugin window closure, applied afterwards.
enum WinAction {
    RefreshMs(u64),
    Pause(bool),
    RefreshNow,
    StressStart {
        targets: Vec<String>,
        intensity: u32,
        duration_s: u64,
    },
    StressStop,
    RequestIndex,
    InstallPlugin(String),
    PluginAction {
        name: String,
        arg: serde_json::Value,
    },
}

pub struct App {
    page: Page,
    tx: Sender<Cmd>,
    rx: Receiver<Msg>,
    windows: Vec<PluginWindow>,
    pending_focus: Option<String>,
    plugins: Vec<manager::InstalledPlugin>,
    index: Option<Result<Vec<IndexEntry>, String>>,
    index_requested: bool,
    logs: Vec<audit::Entry>,
    status: String,
    status_error: bool,
    update_state: Option<Result<update::Check, String>>,
    update_download: Option<Result<String, String>>,
    update_progress: Option<(u64, Option<u64>)>,
    confirm: Option<ConfirmState>,
    refresh_ms: u64,
    install_file_path: String,
    titled_zh: bool,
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
        let (page, initial_plugins): (Page, Vec<&str>) =
            match std::env::var("RBST_PAGE").ok().as_deref() {
                Some("update") => (Page::Update, vec![]),
                Some("logs") => (Page::Logs, vec![]),
                Some("about") => (Page::About, vec![]),
                Some("stress") => (Page::Plugins, vec!["stress-test"]),
                Some("sysinfo") | Some("system-info") => (Page::Plugins, vec!["system-info"]),
                Some("device-tree") => (Page::Plugins, vec!["device-tree"]),
                Some("boot-log") => (Page::Plugins, vec!["boot-log"]),
                _ => (Page::Plugins, vec![]),
            };
        let windows: Vec<PluginWindow> = initial_plugins
            .iter()
            .map(|id| {
                let _ = cmd_tx.send(Cmd::Subscribe(id.to_string()));
                PluginWindow::new(id)
            })
            .collect();
        Self {
            page,
            tx: cmd_tx,
            rx: msg_rx,
            windows,
            pending_focus: None,
            plugins: manager::installed(),
            index: None,
            index_requested: false,
            logs: audit::tail(200),
            status: t("Ready", "就绪").to_string(),
            status_error: false,
            update_state: None,
            update_download: None,
            update_progress: None,
            confirm: None,
            refresh_ms: s.refresh(),
            install_file_path: String::new(),
            titled_zh: i18n::is_zh(),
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
                Msg::View(id, r) => {
                    if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                        match r {
                            Ok(v) => {
                                if w.action_input.is_empty() {
                                    if let Some(a) =
                                        v.actions.iter().find(|a| !a.input.is_empty() || a.prompt)
                                    {
                                        w.action_input = a.input.clone();
                                    }
                                }
                                w.view = Some(v);
                                w.error = None;
                            }
                            Err(e) => w.error = Some(e),
                        }
                    }
                }
                Msg::Plugins(p) => self.plugins = p,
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
                    self.plugins = manager::installed();
                    if self.windows.iter().any(|w| w.id == id && w.view.is_none()) {
                        self.tx.send(Cmd::Subscribe(id)).ok();
                    }
                }
                Msg::Uninstalled(id) => {
                    self.set_status(format!("{} {}", t("Uninstalled:", "已卸载："), id), false);
                    self.windows.retain(|w| w.id != id);
                    if self
                        .confirm
                        .as_ref()
                        .map(|c| c.window.as_deref() == Some(id.as_str()))
                        .unwrap_or(false)
                    {
                        self.confirm = None;
                    }
                    self.plugins = manager::installed();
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
                Msg::ActionResult { id, name, result } => {
                    if id == "stress-test" && name == "start" {
                        match result {
                            Ok(_) => self.set_status(
                                t("Stress test started", "压力测试已启动").to_string(),
                                false,
                            ),
                            Err(e) => self.set_status(e, true),
                        }
                    } else if id == "stress-test" && name == "stop" {
                        match result {
                            Ok(_) => self.set_status(
                                t("Stress test stopped", "压力测试已停止").to_string(),
                                false,
                            ),
                            Err(e) => self.set_status(e, true),
                        }
                    } else if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                        match result {
                            Ok(v) => {
                                w.message = v
                                    .get("message")
                                    .and_then(|m| m.as_str())
                                    .or_else(|| v.get("path").and_then(|m| m.as_str()))
                                    .map(|s| s.to_string())
                                    .unwrap_or_default();
                            }
                            Err(e) => {
                                w.message = e.clone();
                                self.set_status(e, true);
                            }
                        }
                    } else if let Err(e) = result {
                        self.set_status(e, true);
                    }
                }
                Msg::UpdateChecked(r) => self.update_state = Some(r),
                Msg::UpdateProgress { done, total } => {
                    self.update_progress = Some((done, total));
                    if self
                        .status
                        .starts_with(&t("Downloading update", "正在下载更新"))
                    {
                        self.status = format!(
                            "{} {}",
                            t("Downloading update", "正在下载更新"),
                            update::progress_text(done, total)
                        );
                    }
                }
                Msg::UpdateDownloaded(r) => {
                    self.update_progress = None;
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
        self.open_confirm_in(None, action, target, message, pending);
    }

    fn open_confirm_in(
        &mut self,
        window: Option<String>,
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
            window,
        });
    }

    fn run_pending(&mut self, c: ConfirmState) {
        match c.pending {
            Pending::InstallPlugin(id) => {
                self.tx.send(Cmd::InstallPlugin(id)).ok();
                self.set_status(t("Installing plugin…", "正在安装插件…").to_string(), false);
            }
            Pending::InstallPluginFile(path) => {
                self.tx.send(Cmd::InstallPluginFile(path)).ok();
                self.set_status(
                    t("Installing plugin from file…", "正在从文件安装插件…").to_string(),
                    false,
                );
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

    /// Open a plugin in its own window (or focus the existing one).
    fn open_plugin(&mut self, id: &str) {
        if self.windows.iter().any(|w| w.id == id) {
            self.pending_focus = Some(id.to_string());
            return;
        }
        self.windows.push(PluginWindow::new(id));
        self.tx.send(Cmd::Subscribe(id.to_string())).ok();
    }

    fn cancel_confirm(&mut self, c: ConfirmState) {
        audit::log(
            "gui",
            c.action,
            &c.target,
            "cancelled",
            "user cancelled at prompt",
        );
        self.set_status(t("Cancelled", "已取消").to_string(), false);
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
                        settings::save_lang(true);
                    }
                    if ui.selectable_label(!zh, "English").clicked() && zh {
                        i18n::set_zh(false);
                        settings::save_lang(false);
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
                    ui.label(RichText::new(line).weak().monospace().size(13.0));
                }
            });
    }

    /// Render all open plugin windows; each gets its own OS window.
    fn plugin_windows(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.pending_focus.take() {
            ctx.send_viewport_cmd_to(
                egui::ViewportId::from_hash_of(("rbt-plugin", id)),
                egui::ViewportCommand::Focus,
            );
        }
        if self.windows.is_empty() {
            return;
        }
        let windows = std::mem::take(&mut self.windows);
        let mut keep: Vec<PluginWindow> = Vec::with_capacity(windows.len());
        let installed_ids: Vec<String> =
            self.plugins.iter().map(|p| p.manifest.id.clone()).collect();
        let refresh_ms = self.refresh_ms;
        let tx = self.tx.clone();
        let mut confirm = self.confirm.take();

        for mut w in windows {
            let vid = egui::ViewportId::from_hash_of(("rbt-plugin", w.id.clone()));
            let view_title = w
                .view
                .as_ref()
                .map(|v| v.title.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| w.id.clone());
            let title = format!("{} · {} v{}", view_title, ver::APP_NAME, ver::VERSION);
            let builder = egui::ViewportBuilder::default()
                .with_title(title)
                .with_inner_size([960.0, 760.0])
                .with_min_inner_size([640.0, 480.0]);
            let installed = installed_ids.iter().any(|x| x == &w.id);
            let mut actions: Vec<WinAction> = Vec::new();
            let mut closed = false;
            let mut confirm_outcome: Option<bool> = None;

            ctx.show_viewport_immediate(vid, builder, |ctx, _class| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    plugin_ui(ui, &mut w, installed, refresh_ms, &tx, &mut actions);
                });
                let belongs = confirm
                    .as_ref()
                    .map(|c| c.window.as_deref() == Some(w.id.as_str()))
                    .unwrap_or(false);
                if belongs {
                    if let Some(c) = confirm.as_mut() {
                        confirm_ui(ctx, c, &mut confirm_outcome);
                    }
                }
                if ctx.input(|i| i.viewport().close_requested()) {
                    closed = true;
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            });

            if let Some(ok) = confirm_outcome {
                if let Some(c) = confirm.take() {
                    if ok {
                        self.run_pending(c);
                    } else {
                        self.cancel_confirm(c);
                    }
                }
            }
            for act in actions {
                match act {
                    WinAction::RefreshMs(ms) => {
                        self.refresh_ms = ms;
                        self.tx.send(Cmd::SetRefreshMs(ms)).ok();
                    }
                    WinAction::Pause(p) => {
                        w.paused = p;
                        if p {
                            self.tx.send(Cmd::Unsubscribe(w.id.clone())).ok();
                        } else {
                            self.tx.send(Cmd::Subscribe(w.id.clone())).ok();
                        }
                    }
                    WinAction::RefreshNow => {
                        self.tx.send(Cmd::PollNow(Some(w.id.clone()))).ok();
                    }
                    WinAction::StressStart {
                        targets,
                        intensity,
                        duration_s,
                    } => {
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
                        self.open_confirm_in(
                            Some(w.id.clone()),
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
                    WinAction::StressStop => {
                        self.tx
                            .send(Cmd::PluginAction {
                                id: w.id.clone(),
                                name: "stop".into(),
                                arg: serde_json::json!({}),
                            })
                            .ok();
                    }
                    WinAction::PluginAction { name, arg } => {
                        self.tx
                            .send(Cmd::PluginAction {
                                id: w.id.clone(),
                                name,
                                arg,
                            })
                            .ok();
                    }
                    WinAction::RequestIndex => self.request_index(),
                    WinAction::InstallPlugin(id) => {
                        let pid = id.clone();
                        self.open_confirm_in(
                            Some(w.id.clone()),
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
                            Pending::InstallPlugin(id),
                        );
                    }
                }
            }
            if closed {
                self.tx.send(Cmd::Unsubscribe(w.id.clone())).ok();
                if confirm
                    .as_ref()
                    .map(|c| c.window.as_deref() == Some(w.id.as_str()))
                    .unwrap_or(false)
                {
                    confirm = None;
                }
            } else {
                keep.push(w);
            }
        }
        self.windows = keep;
        // Keep any confirm opened by window actions this frame; otherwise
        // restore the modal state that was being drawn.
        if self.confirm.is_none() {
            self.confirm = confirm;
        }
    }

    fn plugins_page(&mut self, ui: &mut egui::Ui) {
        ui.heading(t("Plugins", "插件管理"));
        ui.label(
            RichText::new(t(
                "Features are extensions installed as plugins. Opened plugins get their own window.",
                "功能以插件形式提供，打开插件会新开一个窗口。",
            ))
            .weak()
            .size(14.0),
        );
        ui.add_space(6.0);
        let incompatible = manager::incompatible();
        if !incompatible.is_empty() {
            ui.colored_label(
                Color32::from_rgb(0xff, 0x95, 0x00),
                format!(
                    "{}: {}{}",
                    t(
                        "Incompatible old plugins found — reinstall them from the index",
                        "发现不兼容的旧插件，请从索引重新安装"
                    ),
                    incompatible
                        .iter()
                        .map(|(id, _)| id.clone())
                        .collect::<Vec<_>>()
                        .join(", "),
                    ""
                ),
            );
        }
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
                            self.open_plugin(&id);
                        }
                    });
                });
                ui.label(RichText::new(p.dir.display().to_string()).weak().size(13.0));
            });
        }
        ui.add_space(8.0);
        ui.label(RichText::new(t("Install from file", "从文件安装")).strong());
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.install_file_path)
                    .hint_text("/path/to/plugin.rbtp")
                    .desired_width(520.0),
            );
            if ui.button(t("Install from file", "从文件安装")).clicked() {
                let path = self.install_file_path.trim().to_string();
                if path.is_empty() {
                    self.set_status(
                        t(
                            "Enter the path to a .rbtp file first",
                            "请先输入 .rbtp 文件路径",
                        )
                        .to_string(),
                        true,
                    );
                } else {
                    let target = path.clone();
                    self.open_confirm(
                        "plugin.install",
                        &target,
                        format!(
                            "{} {}?",
                            t("Install plugin from file:", "从文件安装插件："),
                            path
                        ),
                        Pending::InstallPluginFile(path),
                    );
                }
            }
        });
        ui.label(
            RichText::new(t(
                "A local .rbtp package is installed without downloading; only plugin.toml + bin/<exe> are accepted.",
                "本地 .rbtp 插件包直接安装（不下载），只接受 plugin.toml 与 bin/<可执行文件>。",
            ))
            .weak()
            .size(13.0),
        );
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
                let entries: Vec<IndexEntry> = pindex::platform_entries(entries);
                for e in entries.iter() {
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
            .size(13.0),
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
                        "应用更新为预留接口，只查看已下载的安装包。",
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
                        .size(18.0),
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
        if let Some((done, total)) = self.update_progress {
            ui.add_space(8.0);
            ui.label(format!(
                "{} {}",
                t("Downloading update", "正在下载更新"),
                update::progress_text(done, total)
            ));
            let frac = (update::progress_percent(done, total).unwrap_or(0.0) / 100.0) as f32;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(320.0, 16.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, 3.0, Color32::from_rgb(40, 40, 50));
            let mut fill = rect;
            fill.set_width(rect.width() * frac);
            ui.painter()
                .rect_filled(fill, 3.0, Color32::from_rgb(0x32, 0xad, 0xe6));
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
                    .size(13.0),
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
                            .size(14.0)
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
                        font_id: FontId::monospace(22.0),
                        color,
                        ..Default::default()
                    };
                    job.append(&ch.to_string(), 0.0, fmt);
                }
                let fmt = TextFormat {
                    font_id: FontId::monospace(22.0),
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

    /// Confirm modal for actions triggered from the main window.
    fn confirm_main_modal(&mut self, ctx: &egui::Context) {
        let belongs = self
            .confirm
            .as_ref()
            .map(|c| c.window.is_none())
            .unwrap_or(false);
        if !belongs {
            return;
        }
        let mut close: Option<bool> = None;
        if let Some(c) = self.confirm.as_mut() {
            confirm_ui(ctx, c, &mut close);
        }
        match close {
            Some(true) => {
                let c = self.confirm.take().unwrap();
                self.run_pending(c);
            }
            Some(false) => {
                let c = self.confirm.take().unwrap();
                self.cancel_confirm(c);
            }
            None => {}
        }
    }
}

/// Draw the confirm dialog body; `close` gets `Some(true)` on confirm, `Some(false)` on cancel.
fn confirm_ui(ctx: &egui::Context, c: &mut ConfirmState, close: &mut Option<bool>) {
    egui::Window::new(t("Confirm", "确认操作"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(&c.message);
            ui.add_space(6.0);
            match &c.req {
                Requirement::Simple => {
                    ui.horizontal(|ui| {
                        if ui.button(t("Confirm", "确认")).clicked() {
                            *close = Some(true);
                        }
                        if ui.button(t("Cancel", "取消")).clicked() {
                            *close = Some(false);
                        }
                    });
                }
                Requirement::Typed(tok) => {
                    ui.colored_label(
                        Color32::from_rgb(0xff, 0x95, 0x00),
                        format!("{}:", t("Type this token to confirm", "请输入确认词以继续")),
                    );
                    ui.label(RichText::new(format!("[{tok}]")).strong().monospace());
                    ui.add(egui::TextEdit::singleline(&mut c.input).desired_width(260.0));
                    let ok = c.input == *tok;
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(ok, egui::Button::new(t("Confirm", "确认")))
                            .clicked()
                        {
                            *close = Some(true);
                        }
                        if ui.button(t("Cancel", "取消")).clicked() {
                            *close = Some(false);
                        }
                    });
                }
                Requirement::None => {
                    if ui.button(t("OK", "好")).clicked() {
                        *close = Some(true);
                    }
                }
            }
        });
}

/// Draw one plugin window's content.
fn plugin_ui(
    ui: &mut egui::Ui,
    w: &mut PluginWindow,
    installed: bool,
    refresh_ms: u64,
    tx: &Sender<Cmd>,
    actions: &mut Vec<WinAction>,
) {
    let plugin_id = w.id.clone();
    ui.horizontal(|ui| {
        let title = w
            .view
            .as_ref()
            .map(|v| v.title.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| plugin_id.clone());
        ui.heading(title);
        if plugin_id != "stress-test" {
            ui.separator();
            let mut ms = refresh_ms;
            egui::ComboBox::from_id_salt("refresh_ms")
                .selected_text(format!("{:.1}s", ms as f64 / 1000.0))
                .show_ui(ui, |ui| {
                    for v in [500u64, 1000, 2000, 5000] {
                        ui.selectable_value(&mut ms, v, format!("{:.1}s", v as f64 / 1000.0));
                    }
                });
            if ms != refresh_ms {
                actions.push(WinAction::RefreshMs(ms));
            }
            ui.label(t("refresh", "刷新间隔"));
            if ui
                .button(if w.paused {
                    t("Resume", "继续")
                } else {
                    t("Pause", "暂停")
                })
                .clicked()
            {
                actions.push(WinAction::Pause(!w.paused));
            }
            if ui.button(t("Refresh now", "立即刷新")).clicked() && !w.paused {
                let _ = tx;
                actions.push(WinAction::RefreshNow);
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
            actions.push(WinAction::RequestIndex);
            actions.push(WinAction::InstallPlugin(plugin_id.clone()));
        }
        actions.push(WinAction::RequestIndex);
        return;
    }
    if plugin_id == "stress-test" {
        stress_bar_ui(ui, w, actions);
        ui.separator();
    }
    if let Some(err) = w.error.clone() {
        ui.colored_label(Color32::from_rgb(0xff, 0x45, 0x3a), err);
        return;
    }
    let Some(view) = w.view.clone() else {
        ui.label(RichText::new(t("Collecting…", "正在采集…")).weak());
        return;
    };
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !view.items.is_empty() {
                for it in &view.items {
                    let text = if it.detail.is_empty() {
                        it.label.clone()
                    } else {
                        format!("{:<38} {}", it.label, it.detail)
                    };
                    if ui.selectable_label(it.selected, text).clicked() {
                        actions.push(WinAction::PluginAction {
                            name: "select".into(),
                            arg: serde_json::json!({ "item": it.id }),
                        });
                    }
                }
                ui.add_space(6.0);
            }
            if !view.actions.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for a in &view.actions {
                        let takes_input = !a.input.is_empty() || a.prompt;
                        if takes_input {
                            ui.add(
                                egui::TextEdit::singleline(&mut w.action_input)
                                    .desired_width(420.0),
                            );
                        }
                        let label = if a.label.is_empty() {
                            a.id.clone()
                        } else {
                            a.label.clone()
                        };
                        if ui.button(label).clicked() {
                            let arg = if takes_input {
                                serde_json::json!({ "path": w.action_input })
                            } else {
                                serde_json::json!({})
                            };
                            actions.push(WinAction::PluginAction {
                                name: a.id.clone(),
                                arg,
                            });
                        }
                    }
                });
                ui.add_space(6.0);
            }
            if !w.message.is_empty() {
                ui.label(RichText::new(&w.message).weak().size(14.0));
                ui.add_space(4.0);
            }
            for sec in &view.sections {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(
                        RichText::new(&sec.title)
                            .strong()
                            .size(18.0)
                            .color(Color32::from_rgb(0xff, 0x95, 0x00)),
                    );
                    egui::Grid::new(format!("grid-{}", sec.title))
                        .num_columns(2)
                        .spacing([24.0, 5.0])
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
                                        ui.label(RichText::new(&row.note).weak().size(13.0));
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
                                        egui::vec2(260.0, 16.0),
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
            if !view.lines.is_empty() {
                ui.add_space(4.0);
                for l in &view.lines {
                    if l.contains('\x1b') {
                        // Coloured plugin lines (ANSI SGR, e.g. journal priority).
                        let mut job = egui::text::LayoutJob::default();
                        for (text, color) in rainbow_core::ansi::parse_ansi(l) {
                            let color = match color {
                                Some((r, g, b)) => Color32::from_rgb(r, g, b),
                                None => ui.visuals().text_color(),
                            };
                            job.append(
                                &text,
                                0.0,
                                TextFormat {
                                    font_id: FontId::monospace(13.0),
                                    color,
                                    ..Default::default()
                                },
                            );
                        }
                        ui.label(job);
                    } else {
                        ui.label(RichText::new(l).monospace().size(13.0));
                    }
                }
            }
        });
}

fn stress_bar_ui(ui: &mut egui::Ui, w: &mut PluginWindow, actions: &mut Vec<WinAction>) {
    let running = w
        .view
        .as_ref()
        .map(|v| v.is_running_state())
        .unwrap_or(false);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.label(RichText::new(t("Load targets", "加压目标")).strong());
        ui.horizontal(|ui| {
            for (id, label) in [
                ("cpu", "CPU"),
                ("gpu", "GPU"),
                ("disk", t("Disk", "磁盘")),
                ("mem", t("Memory", "内存")),
            ] {
                let mut on = w.stress_targets.iter().any(|x| x == id);
                if ui.checkbox(&mut on, label).changed() {
                    if on {
                        if !w.stress_targets.iter().any(|x| x == id) {
                            w.stress_targets.push(id.to_string());
                        }
                    } else {
                        w.stress_targets.retain(|x| x != id);
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(t("Intensity", "强度"));
            ui.add(egui::Slider::new(&mut w.stress_intensity, 10..=100).suffix("%"));
            ui.separator();
            ui.label(t("Duration", "时长"));
            for (secs, label) in [
                (30u64, "30s".to_string()),
                (60, "60s".to_string()),
                (120, "120s".to_string()),
                (300, "300s".to_string()),
                (0, t("unlimited", "不限").to_string()),
            ] {
                ui.selectable_value(&mut w.stress_duration, secs, label);
            }
        });
        ui.horizontal(|ui| {
            let can_start = !w.stress_targets.is_empty() && !running;
            if ui
                .add_enabled(
                    can_start,
                    egui::Button::new(t("Start stress test", "开始压力测试")),
                )
                .clicked()
            {
                actions.push(WinAction::StressStart {
                    targets: w.stress_targets.clone(),
                    intensity: w.stress_intensity,
                    duration_s: w.stress_duration,
                });
            }
            if ui
                .add_enabled(running, egui::Button::new(t("Stop", "停止")))
                .clicked()
            {
                actions.push(WinAction::StressStop);
            }
            if w.stress_targets.is_empty() {
                ui.label(
                    RichText::new(t("pick at least one target", "请至少勾选一项"))
                        .color(Color32::from_rgb(0xff, 0x95, 0x00)),
                );
            }
        });
    });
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
                    .size(18.0)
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
                    ui.label(RichText::new(text).color(col).size(14.0));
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
        let width = ui.available_width().clamp(300.0, 900.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 160.0), egui::Sense::hover());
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
            FontId::monospace(12.0),
            Color32::from_rgb(120, 126, 140),
        );
        p.text(
            egui::pos2(rect.left() + 4.0, rect.bottom() - 8.0),
            egui::Align2::LEFT_CENTER,
            format!("{lo:.1}"),
            FontId::monospace(12.0),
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
        egui::CentralPanel::default().show(ctx, |ui| match self.page {
            Page::Plugins => self.plugins_page(ui),
            Page::Update => self.update_page(ui),
            Page::Logs => self.logs_page(ui),
            Page::About => self.about_page(ui),
        });
        self.restart_modal(ctx);
        self.confirm_main_modal(ctx);
        self.plugin_windows(ctx);
    }
}
