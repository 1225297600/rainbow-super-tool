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
use rainbow_core::view::View;
use std::sync::mpsc::{Receiver, Sender};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    SysInfo,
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
}

impl App {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let s = settings::load();
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<Cmd>();
        let (msg_tx, msg_rx) = std::sync::mpsc::channel::<Msg>();
        worker::spawn(cmd_rx, msg_tx, s.clone());
        let _ = cmd_tx.send(Cmd::RefreshPlugins);
        let _ = cmd_tx.send(Cmd::ReloadLogs);
        let _ = cmd_tx.send(Cmd::Subscribe(Some("system-info".to_string())));
        let initial_page = match std::env::var("RBST_PAGE").ok().as_deref() {
            Some("plugins") => Page::Plugins,
            Some("update") => Page::Update,
            Some("logs") => Page::Logs,
            Some("about") => Page::About,
            _ => Page::SysInfo,
        };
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
                    if self.page == Page::SysInfo {
                        self.tx
                            .send(Cmd::Subscribe(Some("system-info".into())))
                            .ok();
                    }
                }
                Msg::Uninstalled(id) => {
                    self.set_status(format!("{} {}", t("Uninstalled:", "已卸载："), id), false);
                    self.view = None;
                }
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
        }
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
                ui.selectable_value(&mut self.page, Page::SysInfo, t("System Info", "系统信息"));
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

    fn system_info_page(&mut self, ui: &mut egui::Ui) {
        let installed = self.plugins.iter().any(|p| p.manifest.id == "system-info");
        ui.horizontal(|ui| {
            ui.heading(t("System Info", "系统信息"));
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
                    Some("system-info".to_string())
                };
                self.tx.send(Cmd::Subscribe(sub)).ok();
            }
            if ui.button(t("Refresh now", "立即刷新")).clicked() && !self.paused {
                self.tx.send(Cmd::PollNow).ok();
            }
        });
        ui.separator();
        if !installed {
            ui.label(t(
                "The default System Info plugin is not installed.",
                "默认的系统信息插件未安装。",
            ));
            if ui
                .button(t(
                    "Install system-info from index",
                    "从索引安装 system-info",
                ))
                .clicked()
            {
                self.open_confirm(
                    "plugin.install",
                    "system-info",
                    t(
                        "Install the system-info plugin from the plugin index?",
                        "从插件索引安装 system-info 插件？",
                    )
                    .to_string(),
                    Pending::InstallPlugin("system-info".into()),
                );
            }
            self.request_index();
            return;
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
                            self.page = Page::SysInfo;
                            self.view = None;
                            self.tx.send(Cmd::Subscribe(Some(p.manifest.id.clone()))).ok();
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

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
        self.top_bar(ctx);
        self.bottom_bar(ctx);
        egui::CentralPanel::default().show(ctx, |ui| match self.page {
            Page::SysInfo => self.system_info_page(ui),
            Page::Plugins => self.plugins_page(ui),
            Page::Update => self.update_page(ui),
            Page::Logs => self.logs_page(ui),
            Page::About => self.about_page(ui),
        });
        self.confirm_modal(ctx);
    }
}
