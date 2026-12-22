//! Interactive menuconfig-style TUI for `rbt`.
//!
//! Layout (classic menuconfig):
//!   ┌ title ───────────────────────────────────────────────┐
//!   │  menu list (highlighted selection)   │ description  │
//!   │                                      │ of selection │
//!   ├ status ──────────────────────────────────────────────┤
//!   │ ↑↓ Move  Enter Select  Esc Back  L Language  Q Quit  │
//!   └──────────────────────────────────────────────────────┘

use rainbow_core::audit;
use rainbow_core::branding;
use rainbow_core::confirm::{self, Requirement};
use rainbow_core::i18n::{self, t};
use rainbow_core::plugin::{index as pindex, manager, IndexEntry, PluginProc};
use rainbow_core::settings;
use rainbow_core::update;
use rainbow_core::version as ver;
use rainbow_core::view::View;
use serde_json::json;
use std::io::{IsTerminal, Write};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const REV: &str = "\x1b[7m";
const RAIN: [(u8, u8, u8); 7] = branding::PALETTE;

fn rgb(r: u8, g: u8, b: u8) -> String {
    format!("\x1b[38;2;{r};{g};{b}m")
}
fn accent() -> String {
    rgb(0x32, 0xad, 0xe6)
}
fn ok_col() -> String {
    rgb(0x34, 0xc7, 0x59)
}
fn warn_col() -> String {
    rgb(0xff, 0x95, 0x00)
}
fn err_col() -> String {
    rgb(0xff, 0x2d, 0x55)
}

#[derive(Clone, PartialEq)]
enum Page {
    Main,
    View(String), // plugin id
    Stress,
    Plugins,
    Index,
    InstallFile,
    Uninstall,
    Update,
    Logs,
    About,
}

enum Pending {
    PluginInstall(String),
    PluginUninstall(String),
    UpdateDownload,
    UpdateApply,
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
    input: String,
    prompt: String,
    pending: Pending,
}

/// Background update job messages (check / download run off the event loop).
enum UpdateJobMsg {
    CheckDone(Result<update::Check, String>),
    Progress(u64, Option<u64>),
    DownloadDone(Result<String, String>),
}

/// Background plugin-management job messages (index fetch / install run off
/// the event loop so the UI never freezes waiting for a network call).
enum PluginJobMsg {
    IndexDone(Result<Vec<IndexEntry>, String>),
    InstallDone(String, Result<rainbow_core::PluginManifest, String>),
}

/// Text prompt for a plugin view action that requires the user to type an
/// input (e.g. opening a `.dtb` file).
struct ViewPrompt {
    action: String,
    label: String,
    buf: String,
}

struct App {
    page: Page,
    sel: usize,
    scroll: usize,
    status: String,
    status_is_error: bool,
    plugin_proc: Option<(String, Option<PluginProc>)>,
    view: Option<View>,
    view_error: Option<String>,
    last_poll: Option<Instant>,
    refresh_ms: u64,
    paused: bool,
    logs: Vec<audit::Entry>,
    index: Option<Result<Vec<IndexEntry>, String>>,
    update_result: Option<String>,
    update_job: Option<Receiver<UpdateJobMsg>>,
    update_progress: Option<(u64, Option<u64>)>,
    plugin_job: Option<Receiver<PluginJobMsg>>,
    confirm: Option<ConfirmState>,
    view_prompt: Option<ViewPrompt>,
    quit: bool,
    // generic plugin-view interaction state
    view_cursor: usize,
    view_item_ids: Vec<String>,
    // install-from-file page input
    file_input: String,
    // stress-test page controls
    stress_sel: usize,
    stress_targets: Vec<String>,
    stress_intensity: u32,
    stress_duration: u64,
}

impl App {
    fn new() -> Self {
        let s = settings::load();
        Self {
            page: Page::Main,
            sel: 0,
            scroll: 0,
            status: t("Ready", "就绪").to_string(),
            status_is_error: false,
            plugin_proc: None,
            view: None,
            view_error: None,
            last_poll: None,
            refresh_ms: s.refresh(),
            paused: false,
            logs: Vec::new(),
            index: None,
            update_result: None,
            update_job: None,
            update_progress: None,
            plugin_job: None,
            confirm: None,
            view_prompt: None,
            quit: false,
            view_cursor: 0,
            view_item_ids: Vec::new(),
            file_input: String::new(),
            stress_sel: 0,
            stress_targets: vec!["cpu".into()],
            stress_intensity: 30,
            stress_duration: 60,
        }
    }

    fn set_status(&mut self, msg: impl Into<String>, err: bool) {
        self.status = msg.into();
        self.status_is_error = err;
    }

    fn actor() -> &'static str {
        "cli-tui"
    }

    // ---------- data helpers ----------

    fn poll_params() -> serde_json::Value {
        json!({
            "lang": if i18n::is_zh() { "zh" } else { "en" },
            "toolbox_version": ver::VERSION,
            "data_dir": rainbow_core::paths::data_dir().display().to_string(),
            "installed_plugins": manager::installed().len(),
        })
    }

    fn ensure_proc(&mut self, plugin_id: &str) {
        let already = matches!(&self.plugin_proc, Some((id, Some(_))) if id == plugin_id);
        if already {
            return;
        }
        if !matches!(&self.plugin_proc, Some((id, _)) if id == plugin_id) {
            self.view_cursor = 0;
            self.view_item_ids.clear();
        }
        if let Some((_, Some(mut old))) = self.plugin_proc.take() {
            old.shutdown();
        }
        let Some(p) = manager::find(plugin_id) else {
            self.view_error = Some(t("plugin is not installed", "插件未安装").to_string());
            self.plugin_proc = Some((plugin_id.to_string(), None));
            return;
        };
        let manifest = match rainbow_core::PluginManifest::load(&p.dir) {
            Ok(m) => m,
            Err(e) => {
                self.view_error = Some(e);
                self.plugin_proc = Some((plugin_id.to_string(), None));
                return;
            }
        };
        match PluginProc::spawn(&p.dir, &manifest) {
            Ok(proc) => {
                self.plugin_proc = Some((plugin_id.to_string(), Some(proc)));
                self.view_error = None;
                self.last_poll = None;
            }
            Err(e) => {
                self.view_error = Some(e);
                self.plugin_proc = Some((plugin_id.to_string(), None));
            }
        }
    }

    fn poll_now(&mut self) {
        let Some((_, Some(proc))) = &mut self.plugin_proc else {
            return;
        };
        match proc.poll_view(Self::poll_params()) {
            Ok(v) => {
                let ids: Vec<String> = v.items.iter().map(|i| i.id.clone()).collect();
                if ids != self.view_item_ids {
                    self.view_item_ids = ids;
                    self.view_cursor = v
                        .items
                        .iter()
                        .position(|i| i.selected)
                        .unwrap_or(0)
                        .min(v.items.len().saturating_sub(1));
                } else if self.view_cursor >= v.items.len() {
                    self.view_cursor = 0;
                }
                self.view = Some(v);
                self.view_error = None;
            }
            Err(e) => self.view_error = Some(e),
        }
        self.last_poll = Some(Instant::now());
    }

    fn refresh_logs(&mut self) {
        self.logs = audit::tail(500);
    }

    fn back(&mut self) {
        self.page = Page::Main;
        self.sel = 0;
        self.scroll = 0;
    }

    // ---------- main loop ----------

    fn run(&mut self) -> std::io::Result<()> {
        let mut stdout = std::io::stdout();
        terminal::enable_raw_mode()?;
        execute!(stdout, EnterAlternateScreen, Hide)?;
        let res = self.event_loop(&mut stdout);
        let _ = execute!(stdout, Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
        res
    }

    fn event_loop(&mut self, stdout: &mut std::io::Stdout) -> std::io::Result<()> {
        loop {
            self.tick();
            let (w, h) = terminal::size()?;
            let frame = self.render(w as usize, h as usize);
            queue!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;
            write!(stdout, "{frame}")?;
            stdout.flush()?;
            if self.quit {
                return Ok(());
            }
            // wait for a key, but wake up in time to refresh the live view
            let timeout = if self.update_job.is_some() || self.plugin_job.is_some() {
                Duration::from_millis(150)
            } else if matches!(self.page, Page::View(_)) && !self.paused {
                Duration::from_millis(self.refresh_ms.clamp(200, 2000))
            } else {
                Duration::from_millis(500)
            };
            if event::poll(timeout)? {
                if let Event::Key(k) = event::read()? {
                    if k.kind == KeyEventKind::Press {
                        self.on_key(k.code, k.modifiers);
                    }
                }
            }
        }
    }

    fn handle_plugin_job(&mut self, msg: PluginJobMsg) {
        match msg {
            PluginJobMsg::IndexDone(r) => match r {
                Ok(v) => {
                    self.set_status(
                        format!("{} {}", t("Index loaded:", "索引已加载："), v.len()),
                        false,
                    );
                    self.index = Some(Ok(v));
                }
                Err(e) => {
                    self.set_status(e.clone(), true);
                    self.index = Some(Err(e));
                }
            },
            PluginJobMsg::InstallDone(id, r) => match r {
                Ok(m) => {
                    self.set_status(
                        format!("{} {} v{}", t("Installed", "已安装"), m.id, m.version),
                        false,
                    );
                    let _ = id;
                    self.start_index_fetch(None);
                }
                Err(e) => self.set_status(e, true),
            },
        }
    }

    fn apply_check_result(r: Result<update::Check, String>) -> String {
        match r {
            Ok(update::Check::UpToDate { current, latest }) => {
                format!("{} {current} ({})", t("up to date:", "已是最新："), latest)
            }
            Ok(update::Check::Available(info)) => format!(
                "{} {} → {}\n{}\n{}",
                t("update available:", "发现更新："),
                ver::VERSION,
                info.version,
                t("Notes:", "更新说明："),
                info.notes
            ),
            Err(e) => format!("{}: {e}", t("check failed", "检查失败")),
        }
    }

    fn tick(&mut self) {
        // background plugin-management job (index fetch / install)
        if let Some(rx) = &self.plugin_job {
            match rx.try_recv() {
                Ok(msg) => {
                    self.plugin_job = None;
                    self.handle_plugin_job(msg);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.plugin_job = None;
                }
            }
        }
        // background update job (check / download) progress + completion
        if let Some(rx) = &self.update_job {
            let mut finished = false;
            loop {
                match rx.try_recv() {
                    Ok(UpdateJobMsg::Progress(done, total)) => {
                        self.update_progress = Some((done, total));
                    }
                    Ok(UpdateJobMsg::CheckDone(r)) => {
                        self.update_result = Some(Self::apply_check_result(r));
                        self.update_progress = None;
                        finished = true;
                        break;
                    }
                    Ok(UpdateJobMsg::DownloadDone(r)) => {
                        self.update_progress = None;
                        match r {
                            Ok(p) => {
                                self.update_result =
                                    Some(format!("{}: {}", t("Downloaded", "已下载"), p));
                                self.set_status(
                                    format!("{}: {}", t("Downloaded", "已下载"), p),
                                    false,
                                );
                            }
                            Err(e) => {
                                self.update_result =
                                    Some(format!("{}: {e}", t("download failed", "下载失败")));
                                self.set_status(e, true);
                            }
                        }
                        finished = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
            if finished {
                self.update_job = None;
            }
        }
        let plugin_id = match self.page.clone() {
            Page::View(id) => Some(id),
            Page::Stress => Some("stress-test".to_string()),
            _ => None,
        };
        if let Some(id) = plugin_id {
            self.ensure_proc(&id);
            let due = self
                .last_poll
                .map(|t| t.elapsed() >= Duration::from_millis(self.refresh_ms))
                .unwrap_or(true);
            if due && !self.paused {
                self.poll_now();
            }
        }
    }

    // ---------- key handling ----------

    fn on_key(&mut self, code: KeyCode, mods: KeyModifiers) {
        if mods.contains(KeyModifiers::CONTROL)
            && matches!(code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            self.quit = true;
            return;
        }
        if self.confirm.is_some() {
            self.on_confirm_key(code);
            return;
        }
        if self.view_prompt.is_some() {
            self.on_view_prompt_key(code);
            return;
        }
        if !matches!(self.page, Page::InstallFile)
            && matches!(code, KeyCode::Char('l') | KeyCode::Char('L'))
        {
            let zh = !i18n::is_zh();
            i18n::set_zh(zh);
            settings::save_lang(zh);
            self.status = if zh {
                "Language switched to 中文 (saved)".to_string()
            } else {
                "Language switched to English (saved)".to_string()
            };
            return;
        }
        match self.page {
            Page::Main => self.on_main_key(code),
            Page::View(_) => self.on_view_key(code),
            Page::Stress => self.on_stress_key(code),
            Page::Plugins => self.on_plugins_key(code),
            Page::Index => self.on_index_key(code),
            Page::InstallFile => self.on_install_file_key(code),
            Page::Uninstall => self.on_uninstall_key(code),
            Page::Update => self.on_update_key(code),
            Page::Logs => self.on_logs_key(code),
            Page::About => self.on_about_key(code),
        }
    }

    fn main_items() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                t("System Info", "系统信息"),
                t(
                    "Hardware / resources / OS / network, live refresh (top-style)",
                    "硬件参数 / 实时资源 / 系统信息 / 网络信息，top 式动态刷新",
                ),
            ),
            (
                t("Stress Test", "压力测试"),
                t(
                    "CPU / GPU / disk / memory load with usage, temperature and OS-latency curves",
                    "CPU / GPU / 磁盘 / 内存加压测试，显示使用率、温度、OS 延迟曲线",
                ),
            ),
            (
                t("Device Tree", "设备树"),
                t(
                    "Reverse-engineer the live device tree (FDT) and export it as a .dts file",
                    "反推系统设备树（FDT），显示节点并导出 .dts 文件",
                ),
            ),
            (
                t("Boot History", "启动记录"),
                t(
                    "Recent boot / restart times, open one boot to read its journal logs",
                    "前几次启动/重启时间，进入某次启动查看该次 journal 日志",
                ),
            ),
            (
                t("Plugins", "插件管理"),
                t(
                    "Manage plugins: list, install from index or file, uninstall",
                    "插件管理：列表、从索引或文件安装、卸载",
                ),
            ),
            (
                t("Update", "更新"),
                t(
                    "Check for updates and download the installer",
                    "检查更新并下载安装包",
                ),
            ),
            (
                t("Operation Log", "操作日志"),
                t("Audit trail of every action", "所有操作审计记录"),
            ),
            (
                t("About", "关于"),
                t("Version, author and logo", "版本、作者与 logo"),
            ),
            (t("Quit", "退出"), t("Leave the tool", "退出工具")),
        ]
    }

    fn on_main_key(&mut self, code: KeyCode) {
        let n = Self::main_items().len();
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.sel = (self.sel + n - 1) % n,
            KeyCode::Down | KeyCode::Char('j') => self.sel = (self.sel + 1) % n,
            KeyCode::Enter | KeyCode::Right | KeyCode::Char(' ') => match self.sel {
                0 | 2 | 3 => {
                    let id = match self.sel {
                        0 => "system-info",
                        2 => "device-tree",
                        _ => "boot-log",
                    };
                    self.page = Page::View(id.into());
                    self.scroll = 0;
                    self.paused = false;
                    self.view = None;
                    self.last_poll = None;
                    self.ensure_proc(id);
                    self.poll_now();
                }
                1 => {
                    self.page = Page::Stress;
                    self.scroll = 0;
                    self.paused = false;
                    self.view = None;
                    self.last_poll = None;
                    self.ensure_proc("stress-test");
                    self.poll_now();
                }
                4 => {
                    self.page = Page::Plugins;
                    self.sel = 0;
                    self.scroll = 0;
                }
                5 => {
                    self.page = Page::Update;
                    self.sel = 0;
                    self.update_result = None;
                }
                6 => {
                    self.page = Page::Logs;
                    self.scroll = 0;
                    self.refresh_logs();
                }
                7 => {
                    self.page = Page::About;
                    self.scroll = 0;
                }
                _ => self.quit = true,
            },
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            _ => {}
        }
    }

    fn on_view_key(&mut self, code: KeyCode) {
        let items_len = self.view.as_ref().map(|v| v.items.len()).unwrap_or(0);
        match code {
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left | KeyCode::Char('q') => self.back(),
            KeyCode::Up | KeyCode::Char('k') if items_len > 0 => {
                self.view_cursor = (self.view_cursor + items_len - 1) % items_len;
            }
            KeyCode::Down | KeyCode::Char('j') if items_len > 0 => {
                self.view_cursor = (self.view_cursor + 1) % items_len;
            }
            KeyCode::Enter if items_len > 0 => {
                if let Some(id) = self
                    .view
                    .as_ref()
                    .and_then(|v| v.items.get(self.view_cursor))
                    .map(|i| i.id.clone())
                {
                    self.plugin_action("select", json!({ "item": id }));
                }
            }
            KeyCode::Char(c) => {
                let act = self.view.as_ref().and_then(|v| {
                    v.actions
                        .iter()
                        .find(|a| !a.key.is_empty() && a.key.eq_ignore_ascii_case(&c.to_string()))
                        .cloned()
                });
                if let Some(a) = act {
                    if a.prompt {
                        self.view_prompt = Some(ViewPrompt {
                            action: a.id.clone(),
                            label: a.label.clone(),
                            buf: a.input.clone(),
                        });
                    } else {
                        let arg = if a.input.is_empty() {
                            json!({})
                        } else {
                            json!({ "path": a.input })
                        };
                        self.plugin_action(&a.id, arg);
                    }
                } else if c == 'p' {
                    self.paused = !self.paused;
                    self.set_status(
                        if self.paused {
                            t("Paused — press P to resume", "已暂停 — 按 P 继续")
                        } else {
                            t("Resumed", "已继续")
                        },
                        false,
                    );
                } else if c == 'r' {
                    self.last_poll = None;
                    self.poll_now();
                }
            }
            KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down => self.scroll += 1,
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::PageDown => self.scroll += 10,
            _ => {}
        }
    }

    /// Keys while the plugin-action text prompt is open (e.g. `.dtb` path).
    fn on_view_prompt_key(&mut self, code: KeyCode) {
        let Some(mut p) = self.view_prompt.take() else {
            return;
        };
        match code {
            KeyCode::Esc => {
                self.set_status(t("Cancelled", "已取消").to_string(), false);
            }
            KeyCode::Backspace => {
                p.buf.pop();
                self.view_prompt = Some(p);
            }
            KeyCode::Enter => {
                let buf = p.buf.trim().to_string();
                if buf.is_empty() {
                    self.set_status(t("Enter a value first", "请先输入内容").to_string(), true);
                    self.view_prompt = Some(p);
                } else {
                    self.plugin_action(&p.action, json!({ "path": buf }));
                }
            }
            KeyCode::Char(c) => {
                p.buf.push(c);
                self.view_prompt = Some(p);
            }
            _ => self.view_prompt = Some(p),
        }
    }

    /// Send a generic plugin action to the plugin shown on the current view
    /// page, refresh the view and report the result in the status bar.
    fn plugin_action(&mut self, name: &str, arg: serde_json::Value) {
        let Page::View(id) = self.page.clone() else {
            return;
        };
        self.ensure_proc(&id);
        let res = match &mut self.plugin_proc {
            Some((_, Some(proc))) => proc.action(name, arg),
            _ => Err(t("plugin is not installed", "插件未安装").to_string()),
        };
        let audit_action = match name {
            "start" => "stress.start",
            "stop" => "stress.stop",
            _ => "plugin.action",
        };
        match res {
            Ok(v) => {
                let detail = serde_json::to_string(&v).unwrap_or_default();
                audit::log(Self::actor(), audit_action, &id, "ok", &detail);
                if let Some(msg) = v
                    .get("message")
                    .and_then(|m| m.as_str())
                    .or_else(|| v.get("path").and_then(|m| m.as_str()))
                {
                    self.set_status(msg.to_string(), false);
                }
                if let Some(viewv) = v.get("view") {
                    if let Ok(newv) = serde_json::from_value::<View>(viewv.clone()) {
                        let ids: Vec<String> = newv.items.iter().map(|i| i.id.clone()).collect();
                        if ids != self.view_item_ids {
                            self.view_item_ids = ids;
                            self.view_cursor = newv
                                .items
                                .iter()
                                .position(|i| i.selected)
                                .unwrap_or(0)
                                .min(newv.items.len().saturating_sub(1));
                        }
                        self.view = Some(newv);
                    }
                }
            }
            Err(e) => {
                audit::log(Self::actor(), audit_action, &id, "error", &e);
                self.set_status(e, true);
            }
        }
        self.last_poll = None;
        self.poll_now();
    }

    fn on_stress_key(&mut self, code: KeyCode) {
        const ROWS: usize = 9;
        match code {
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Char('q') => self.back(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.stress_sel = (self.stress_sel + ROWS - 1) % ROWS;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.stress_sel = (self.stress_sel + 1) % ROWS;
            }
            KeyCode::Left | KeyCode::Right => {
                let right = code == KeyCode::Right;
                match self.stress_sel {
                    4 => {
                        self.stress_intensity = if right {
                            (self.stress_intensity + 10).min(100)
                        } else {
                            self.stress_intensity.saturating_sub(10).max(10)
                        };
                    }
                    5 => {
                        const STEPS: [u64; 6] = [30, 60, 120, 300, 600, 0];
                        let idx = STEPS
                            .iter()
                            .position(|&x| x == self.stress_duration)
                            .unwrap_or(1);
                        let ni = if right {
                            (idx + 1).min(STEPS.len() - 1)
                        } else {
                            idx.saturating_sub(1)
                        };
                        self.stress_duration = STEPS[ni];
                    }
                    _ => {}
                }
            }
            KeyCode::Char(' ') if self.stress_sel < 4 => {
                let id = ["cpu", "gpu", "disk", "mem"][self.stress_sel];
                if let Some(pos) = self.stress_targets.iter().position(|x| x == id) {
                    self.stress_targets.remove(pos);
                } else {
                    self.stress_targets.push(id.to_string());
                    self.stress_targets.sort_by_key(|x| match x.as_str() {
                        "cpu" => 0,
                        "gpu" => 1,
                        "disk" => 2,
                        _ => 3,
                    });
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => match self.stress_sel {
                6 => {
                    if self.stress_targets.is_empty() {
                        self.set_status(
                            t(
                                "pick at least one target first (Space toggles)",
                                "请先至少勾选一个测试项（空格切换）",
                            )
                            .to_string(),
                            true,
                        );
                        return;
                    }
                    let req = confirm::requirement("stress.start", "");
                    let dur = if self.stress_duration == 0 {
                        t("unlimited", "不限").to_string()
                    } else {
                        format!("{}s", self.stress_duration)
                    };
                    self.confirm = Some(ConfirmState {
                        action: "stress.start",
                        target: "stress-test".into(),
                        req,
                        input: String::new(),
                        prompt: format!(
                            "{}: {} · {}% · {}",
                            t("Start stress test", "启动压力测试"),
                            self.stress_targets.join("+"),
                            self.stress_intensity,
                            dur
                        ),
                        pending: Pending::StressStart {
                            targets: self.stress_targets.clone(),
                            intensity: self.stress_intensity,
                            duration_s: self.stress_duration,
                        },
                    });
                }
                7 => {
                    self.stress_send("stop", json!({}), "stress.stop");
                }
                8 => self.back(),
                _ => {}
            },
            KeyCode::Char('p') => {
                self.paused = !self.paused;
            }
            KeyCode::Char('r') => {
                self.last_poll = None;
                self.poll_now();
            }
            _ => {}
        }
    }

    fn stress_send(&mut self, name: &str, arg: serde_json::Value, audit_action: &str) {
        self.ensure_proc("stress-test");
        let res = match &mut self.plugin_proc {
            Some((_, Some(proc))) => proc.action(name, arg),
            _ => Err(t(
                "stress-test plugin is not installed",
                "stress-test 插件未安装",
            )
            .to_string()),
        };
        match res {
            Ok(v) => {
                let detail = serde_json::to_string(&v).unwrap_or_default();
                audit::log(Self::actor(), audit_action, "stress-test", "ok", &detail);
                self.set_status(format!("{audit_action}: {detail}"), false);
            }
            Err(e) => {
                audit::log(Self::actor(), audit_action, "stress-test", "error", &e);
                self.set_status(e, true);
            }
        }
        self.last_poll = None;
        self.poll_now();
    }

    fn plugins_items(&self) -> Vec<String> {
        let mut v = Vec::new();
        for p in manager::installed() {
            v.push(format!(
                "{} v{} — {}",
                p.manifest.id, p.manifest.version, p.manifest.name
            ));
        }
        v.push(t("[ Install plugin from index… ]", "[ 从索引安装插件… ]").to_string());
        v.push(t("[ Install plugin from file… ]", "[ 从文件安装插件… ]").to_string());
        v.push(t("[ Uninstall a plugin… ]", "[ 卸载插件… ]").to_string());
        v.push(t("[ Back ]", "[ 返回 ]").to_string());
        v
    }

    fn on_plugins_key(&mut self, code: KeyCode) {
        let n = self.plugins_items().len();
        let installed = manager::installed().len();
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.sel = (self.sel + n - 1) % n,
            KeyCode::Down | KeyCode::Char('j') => self.sel = (self.sel + 1) % n,
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left | KeyCode::Char('q') => self.back(),
            KeyCode::Char('r') => {
                self.set_status(t("Reloaded plugin list", "插件列表已刷新"), false);
            }
            KeyCode::Enter => {
                if self.sel < installed {
                    let id = manager::installed()[self.sel].manifest.id.clone();
                    self.page = Page::View(id.clone());
                    self.scroll = 0;
                    self.paused = false;
                    self.view = None;
                    self.last_poll = None;
                    self.ensure_proc(&id);
                    self.poll_now();
                } else if self.sel == installed {
                    self.page = Page::Index;
                    self.sel = 0;
                    self.refresh_index();
                } else if self.sel == installed + 1 {
                    self.page = Page::InstallFile;
                    self.file_input.clear();
                } else if self.sel == installed + 2 {
                    self.page = Page::Uninstall;
                    self.sel = 0;
                } else {
                    self.back();
                }
            }
            _ => {}
        }
    }

    fn refresh_index(&mut self) {
        self.start_index_fetch(Some(
            t("Loading plugin index…", "正在加载插件索引…").to_string(),
        ));
    }

    /// Fetch the plugin index on a background thread; `msg` (if any) goes to
    /// the status bar while the request is in flight.
    fn start_index_fetch(&mut self, msg: Option<String>) {
        let s = settings::load();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let r = pindex::fetch(&s).map(|i| i.plugins);
            let _ = tx.send(PluginJobMsg::IndexDone(r));
        });
        self.plugin_job = Some(rx);
        self.index = None;
        if let Some(m) = msg {
            self.set_status(m, false);
        }
    }

    fn index_entries(&self) -> Vec<IndexEntry> {
        match &self.index {
            Some(Ok(v)) => pindex::platform_entries(v),
            _ => Vec::new(),
        }
    }

    fn on_index_key(&mut self, code: KeyCode) {
        let entries = self.index_entries();
        let n = entries.len().max(1);
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.sel = (self.sel + n - 1) % n,
            KeyCode::Down | KeyCode::Char('j') => self.sel = (self.sel + 1) % n,
            KeyCode::Char('r') => self.refresh_index(),
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left | KeyCode::Char('q') => {
                self.page = Page::Plugins;
                self.sel = 0;
            }
            KeyCode::Enter => {
                if let Some(e) = entries.get(self.sel) {
                    let req = confirm::requirement("plugin.install", &e.id);
                    self.confirm = Some(ConfirmState {
                        action: "plugin.install",
                        target: e.id.clone(),
                        req,
                        input: String::new(),
                        prompt: format!(
                            "{} {} v{} ?",
                            t("Install plugin", "安装插件"),
                            e.id,
                            e.version
                        ),
                        pending: Pending::PluginInstall(e.id.clone()),
                    });
                }
            }
            _ => {}
        }
    }

    fn on_install_file_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Left => {
                self.page = Page::Plugins;
                self.sel = 0;
            }
            KeyCode::Backspace => {
                self.file_input.pop();
            }
            KeyCode::Char('q') if self.file_input.is_empty() => {
                self.page = Page::Plugins;
                self.sel = 0;
            }
            KeyCode::Enter => {
                let path = self.file_input.trim().to_string();
                if path.is_empty() {
                    self.set_status(
                        t(
                            "Enter the path to a .rbtp file first",
                            "请先输入 .rbtp 文件路径",
                        )
                        .to_string(),
                        true,
                    );
                    return;
                }
                match manager::install_from_file(std::path::Path::new(&path), Self::actor()) {
                    Ok(m) => {
                        self.set_status(
                            format!("{} {} v{}", t("Installed", "已安装"), m.id, m.version),
                            false,
                        );
                        self.page = Page::Plugins;
                        self.sel = 0;
                    }
                    Err(e) => self.set_status(e, true),
                }
            }
            KeyCode::Char(c) => self.file_input.push(c),
            _ => {}
        }
    }

    fn render_install_file(&self, rows: &mut Vec<String>, _w: usize, _h: usize) {
        rows.push(
            t(
                "Enter the path of a .rbtp plugin package:",
                "输入 .rbtp 插件包文件路径：",
            )
            .to_string(),
        );
        rows.push(String::new());
        rows.push(format!("{REV} {} {RESET}", self.file_input));
        rows.push(String::new());
        rows.push(format!(
            "{DIM}{}{RESET}",
            t(
                "Enter = install, Esc = back, Backspace = delete",
                "Enter 安装，Esc 返回，Backspace 删除"
            )
        ));
    }

    fn on_uninstall_key(&mut self, code: KeyCode) {
        let list = manager::installed();
        let n = list.len();
        if n == 0 {
            if matches!(
                code,
                KeyCode::Esc | KeyCode::Backspace | KeyCode::Left | KeyCode::Char('q')
            ) {
                self.page = Page::Plugins;
                self.sel = 0;
            }
            return;
        }
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.sel = (self.sel + n - 1) % n,
            KeyCode::Down | KeyCode::Char('j') => self.sel = (self.sel + 1) % n,
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left | KeyCode::Char('q') => {
                self.page = Page::Plugins;
                self.sel = 0;
            }
            KeyCode::Enter => {
                let id = list[self.sel.min(n - 1)].manifest.id.clone();
                let req = confirm::requirement("plugin.uninstall", &id);
                self.confirm = Some(ConfirmState {
                    action: "plugin.uninstall",
                    target: id.clone(),
                    req,
                    input: String::new(),
                    prompt: format!(
                        "{} {} ({})",
                        t("Uninstall plugin", "卸载插件"),
                        id,
                        t(
                            "removes its directory under the data dir; cannot be undone",
                            "会删除数据目录下的插件目录，不可撤销"
                        )
                    ),
                    pending: Pending::PluginUninstall(id),
                });
            }
            _ => {}
        }
    }

    fn update_items(&self) -> Vec<(&'static str, &'static str)> {
        vec![
            (
                t("Check for updates", "检查更新"),
                t(
                    "Compare the running version with the latest release",
                    "与最新 Release 比较版本",
                ),
            ),
            (
                t("Download update", "下载更新"),
                t(
                    "Download the installer for this platform into cache",
                    "下载本平台安装包到缓存目录",
                ),
            ),
            (
                t("Apply update (reserved)", "应用更新（预留）"),
                t(
                    "Self-update is reserved; v0.1 asks you to run the installer",
                    "自替换预留，v0.1 只提示手动运行安装包",
                ),
            ),
            (t("Back", "返回"), t("Back to main menu", "回到主菜单")),
        ]
    }

    fn on_update_key(&mut self, code: KeyCode) {
        let n = self.update_items().len();
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.sel = (self.sel + n - 1) % n,
            KeyCode::Down | KeyCode::Char('j') => self.sel = (self.sel + 1) % n,
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left | KeyCode::Char('q') => self.back(),
            KeyCode::Enter => match self.sel {
                0 => {
                    if self.update_job.is_some() {
                        self.set_status(
                            t("an update task is already running", "已有更新任务在进行")
                                .to_string(),
                            true,
                        );
                    } else {
                        let s = settings::load();
                        let (tx, rx) = mpsc::channel();
                        std::thread::spawn(move || {
                            let r = update::check(&s);
                            let _ = tx.send(UpdateJobMsg::CheckDone(r));
                        });
                        self.update_job = Some(rx);
                        self.update_progress = None;
                        self.update_result =
                            Some(t("Checking for updates…", "正在检查更新…").to_string());
                    }
                }
                1 => {
                    let req = confirm::requirement("update.download", "");
                    self.confirm = Some(ConfirmState {
                        action: "update.download",
                        target: "latest".into(),
                        req,
                        input: String::new(),
                        prompt: t(
                            "Download the latest installer into the cache directory?",
                            "下载最新安装包到缓存目录？",
                        )
                        .to_string(),
                        pending: Pending::UpdateDownload,
                    });
                }
                2 => {
                    let req = confirm::requirement("update.install", "");
                    self.confirm = Some(ConfirmState {
                        action: "update.install",
                        target: "latest".into(),
                        req,
                        input: String::new(),
                        prompt: t(
                            "Apply update (reserved): confirm to inspect the downloaded installer",
                            "应用更新（预留）：确认后查看已下载的安装包",
                        )
                        .to_string(),
                        pending: Pending::UpdateApply,
                    });
                }
                _ => self.back(),
            },
            _ => {}
        }
    }

    fn on_logs_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left | KeyCode::Char('q') => self.back(),
            KeyCode::Up => self.scroll = self.scroll.saturating_add(1),
            KeyCode::Down => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Char('r') => self.refresh_logs(),
            _ => {}
        }
    }

    fn on_about_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left | KeyCode::Char('q') => self.back(),
            KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down => self.scroll += 1,
            _ => {}
        }
    }

    fn on_confirm_key(&mut self, code: KeyCode) {
        let Some(c) = &mut self.confirm else { return };
        let simple = matches!(c.req, Requirement::Simple);
        match code {
            KeyCode::Esc => {
                let act = c.action;
                let target = c.target.clone();
                self.confirm = None;
                audit::log(
                    Self::actor(),
                    act,
                    &target,
                    "cancelled",
                    "user cancelled at prompt",
                );
                self.set_status(t("Cancelled", "已取消"), false);
            }
            KeyCode::Char('y') | KeyCode::Char('Y') if simple => {
                let c = self.confirm.take().unwrap();
                self.execute_pending(c);
            }
            KeyCode::Char('n') | KeyCode::Char('N') if simple => {
                let c = self.confirm.take().unwrap();
                audit::log(
                    Self::actor(),
                    c.action,
                    &c.target,
                    "cancelled",
                    "user said no",
                );
                self.set_status(t("Cancelled", "已取消"), false);
            }
            KeyCode::Char(ch) if !simple => c.input.push(ch),
            KeyCode::Backspace if !simple => {
                c.input.pop();
            }
            KeyCode::Enter if !simple => {
                let c = self.confirm.take().unwrap();
                if confirm::check(c.action, &c.target, false, Some(c.input.as_str())).is_ok() {
                    self.execute_pending(c);
                } else {
                    audit::log(
                        Self::actor(),
                        c.action,
                        &c.target,
                        "refused",
                        "token mismatch",
                    );
                    self.set_status(
                        format!(
                            "{} '{}' {}",
                            t(
                                "Confirmation token mismatch; expected",
                                "确认词不匹配，应输入"
                            ),
                            c.target,
                            t("— cancelled", "— 已取消")
                        ),
                        true,
                    );
                }
            }
            _ => {}
        }
    }

    fn execute_pending(&mut self, c: ConfirmState) {
        let s = settings::load();
        match c.pending {
            Pending::PluginInstall(id) => {
                let s = s.clone();
                let id2 = id.clone();
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let r = pindex::install_from_index(&s, &id2, Self::actor());
                    let _ = tx.send(PluginJobMsg::InstallDone(id2, r));
                });
                self.plugin_job = Some(rx);
                self.set_status(format!("{} {}…", t("Installing", "正在安装"), id), false);
            }
            Pending::PluginUninstall(id) => match manager::uninstall(&id, Self::actor()) {
                Ok(()) => {
                    self.set_status(
                        format!(
                            "{} {} — {}",
                            t("Uninstalled", "已卸载"),
                            id,
                            t("please restart rbt", "请重启 rbt 使卸载生效")
                        ),
                        false,
                    );
                    self.page = Page::Plugins;
                    self.sel = 0;
                }
                Err(e) => self.set_status(e, true),
            },
            Pending::UpdateDownload => {
                if self.update_job.is_some() {
                    self.set_status(
                        t("an update task is already running", "已有更新任务在进行").to_string(),
                        true,
                    );
                } else {
                    let s = s.clone();
                    let actor = Self::actor();
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let mut last = 0u64;
                        let txp = tx.clone();
                        let mut cb = |done: u64, total: Option<u64>| {
                            if done - last >= 128 * 1024 || total == Some(done) || last == 0 {
                                last = done;
                                let _ = txp.send(UpdateJobMsg::Progress(done, total));
                            }
                        };
                        let r = update::fetch(&s).and_then(|info| {
                            update::download_with_progress(&info, actor, &mut cb)
                                .map(|p| p.display().to_string())
                        });
                        let _ = tx.send(UpdateJobMsg::DownloadDone(r));
                    });
                    self.update_job = Some(rx);
                    self.update_progress = Some((0, None));
                    self.update_result =
                        Some(t("Fetching update info…", "正在获取更新信息…").to_string());
                    self.set_status(t("Downloading update…", "正在下载更新…").to_string(), false);
                }
            }
            Pending::UpdateApply => {
                let dir = rainbow_core::paths::downloads_dir();
                let newest = std::fs::read_dir(&dir).ok().and_then(|rd| {
                    rd.flatten()
                        .max_by_key(|e| e.metadata().ok().and_then(|m| m.modified().ok()))
                        .map(|e| e.path())
                });
                match newest {
                    Some(p) => match update::install(&p, Self::actor()) {
                        Ok(msg) => self.set_status(msg, false),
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
                self.stress_send(
                    "start",
                    json!({"targets": targets, "intensity": intensity, "duration_s": duration_s}),
                    "stress.start",
                );
            }
        }
    }

    // ---------- rendering ----------

    fn render(&self, w: usize, h: usize) -> String {
        let mut rows: Vec<String> = Vec::new();
        let page_title: String = match &self.page {
            Page::Main => t("Main Menu", "主菜单").to_string(),
            Page::View(id) => {
                let name = self
                    .view
                    .as_ref()
                    .map(|v| v.title.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| id.clone());
                format!("{} ({})", name, t("live", "实时"))
            }
            Page::Stress => t("Stress Test (live)", "压力测试（实时）").to_string(),
            Page::Plugins => t("Plugins", "插件管理").to_string(),
            Page::Index => t("Install plugin from index", "从索引安装插件").to_string(),
            Page::InstallFile => t("Install plugin from file", "从文件安装插件").to_string(),
            Page::Uninstall => t("Uninstall a plugin", "卸载插件").to_string(),
            Page::Update => t("Update", "更新").to_string(),
            Page::Logs => t("Operation Log", "操作日志").to_string(),
            Page::About => t("About", "关于").to_string(),
        };
        let title = format!(
            "{} v{} — {}{}",
            ver::APP_NAME,
            ver::VERSION,
            page_title,
            if i18n::is_zh() { " [中文]" } else { " [EN]" }
        );
        rows.push(format!("{BOLD}{}{RESET}", accent()) + &title + RESET);
        rows.push("─".repeat(w.min(200)));

        // Bottom block: modal confirm / plugin-action prompt (always fully
        // visible, 2 fixed rows) or the single-row key hint.
        let confirm_rows: Vec<String> = if let Some(c) = &self.confirm {
            self.confirm_lines(c)
        } else if let Some(p) = &self.view_prompt {
            vec![
                format!("{REV}{BOLD} {}: {}▏ {RESET}", p.label, p.buf),
                format!(
                    "{REV}{BOLD} Enter = {}   Esc = {} {RESET}",
                    t("OK", "确定"),
                    t("Cancel", "取消")
                ),
            ]
        } else {
            Vec::new()
        };
        let bottom_rows = if confirm_rows.is_empty() {
            1
        } else {
            confirm_rows.len()
        };
        let body_h = h.saturating_sub(4 + bottom_rows);
        match self.page {
            Page::Main => self.render_main(&mut rows, w, body_h),
            Page::View(_) => self.render_view(&mut rows, w, body_h),
            Page::Stress => self.render_stress(&mut rows, w, body_h),
            Page::Plugins => self.render_plugins(&mut rows, w, body_h),
            Page::Index => self.render_index(&mut rows, w, body_h),
            Page::InstallFile => self.render_install_file(&mut rows, w, body_h),
            Page::Uninstall => self.render_uninstall(&mut rows, w, body_h),
            Page::Update => self.render_update(&mut rows, w, body_h),
            Page::Logs => self.render_logs(&mut rows, w, body_h),
            Page::About => self.render_about(&mut rows, w, body_h),
        }
        while rows.len() < body_h + 2 {
            rows.push(String::new());
        }
        rows.truncate(body_h + 2);

        rows.push("─".repeat(w.min(200)));
        // status line
        let sc = if self.status_is_error {
            err_col()
        } else {
            ok_col()
        };
        rows.push(format!(" {sc}{}{RESET}", self.status));

        // confirmation prompt / action input prompt (modal, fixed bottom rows)
        if !confirm_rows.is_empty() {
            rows.extend(confirm_rows);
        } else {
            let hint = match self.page {
                Page::Main => format!(
                    "{} {}   {} {}   {} {}   {} {}",
                    "↑↓",
                    t("Move", "选择"),
                    "Enter",
                    t("Select", "进入"),
                    "L",
                    t("Language", "语言"),
                    "Q",
                    t("Quit", "退出")
                ),
                Page::View(_)
                    if self
                        .view
                        .as_ref()
                        .map(|v| !v.items.is_empty())
                        .unwrap_or(false) =>
                {
                    format!(
                        "↑↓ {}   Enter {}   Esc {}",
                        t("Select", "选择"),
                        t("Open", "进入"),
                        t("Back", "返回")
                    )
                }
                Page::View(_) => format!(
                    "↑↓ {}   {} {}   {} {}   {} {}",
                    t("Scroll", "滚动"),
                    t("P", "P"),
                    if self.paused {
                        t("Resume", "继续")
                    } else {
                        t("Pause", "暂停")
                    },
                    t("R", "R"),
                    t("Refresh", "刷新"),
                    t("Esc", "Esc"),
                    t("Back", "返回")
                ),
                Page::Stress => format!(
                    "↑↓ {}   Space {}   ←→ {}   Enter {}   Esc {}",
                    t("Move", "选择"),
                    t("Toggle target", "勾选测试项"),
                    t("Adjust", "调整"),
                    t("Start/Stop", "开始/停止"),
                    t("Back", "返回")
                ),
                _ => format!(
                    "↑↓ {}   {} {}   {} {}   {} {}",
                    t("Move", "选择"),
                    t("Enter", "Enter"),
                    t("Select", "进入"),
                    t("L", "L"),
                    t("Language", "语言"),
                    t("Esc", "Esc"),
                    t("Back", "返回")
                ),
            };
            rows.push(format!("{DIM}{hint}{RESET}"));
        }
        // Normalize to exactly `h` visual lines, each clamped to `w` cells:
        // embedded newlines become extra rows, long lines (CJK counts as 2
        // cells) are cut with a trailing reset. Without this a long row wraps
        // in the real terminal, pushes the screen up and corrupts the frame.
        let mut flat: Vec<String> = Vec::new();
        for r in rows {
            for part in r.split('\n') {
                flat.push(truncate_cells(part, w));
            }
        }
        while flat.len() < h {
            flat.push(String::new());
        }
        flat.truncate(h);
        flat.join("\r\n")
    }

    /// Two fixed rows describing the active confirmation prompt: the question
    /// and an always-visible, reverse-video answer row (so it never gets cut
    /// off by a long prompt or a narrow terminal).
    fn confirm_lines(&self, c: &ConfirmState) -> Vec<String> {
        match &c.req {
            Requirement::Typed(tok) => vec![
                format!("{BOLD}{}▌ {}{RESET}", err_col(), c.prompt),
                format!(
                    "{REV}{BOLD} {} [{tok}] {RESET}  {DIM}{}▏  Esc {}{RESET}",
                    t("Type token and Enter:", "输入确认词并回车："),
                    c.input,
                    t("cancel", "取消")
                ),
            ],
            _ => vec![
                format!("{BOLD}{}▌ {}{RESET}", warn_col(), c.prompt),
                format!(
                    "{REV}{BOLD} [Y] {}   [N] {} {RESET}  {DIM}Esc {}{RESET}",
                    t("Confirm", "确认"),
                    t("Cancel", "取消"),
                    t("cancel", "取消")
                ),
            ],
        }
    }

    fn render_main(&self, rows: &mut Vec<String>, w: usize, h: usize) {
        let items = Self::main_items();
        // Entries 0..feature_count are plugin features (numbered); the rest is
        // basic configuration / management, shown under its own heading.
        let feature_count = 4usize;
        let left_w = w.saturating_mul(45) / 100;
        let left_w = left_w.clamp(30, w.saturating_sub(20));
        let plugin_value = |id: &str| {
            if manager::find(id).is_some() {
                t("installed", "已安装").to_string()
            } else {
                t("not installed", "未安装").to_string()
            }
        };
        let values = [
            self.sysinfo_summary(),
            if manager::find("stress-test").is_some() {
                format!("{}% · {}s", self.stress_intensity, self.stress_duration)
            } else {
                t("not installed", "未安装").to_string()
            },
            plugin_value("device-tree"),
            plugin_value("boot-log"),
            format!(
                "{} {}",
                manager::installed().len(),
                t("installed", "个已安装")
            ),
            t("check / download", "检查 / 下载").to_string(),
            format!("{} {}", audit::tail(1000).len(), t("entries", "条")),
            format!("v{}", ver::VERSION),
            String::new(),
        ];
        let desc = items.get(self.sel).map(|i| i.1).unwrap_or("");
        rows.push(format!(
            "{DIM}── {} ────────────────────────────────────────────{RESET}",
            t("Features", "功能")
        ));
        for (i, (label, _)) in items.iter().enumerate() {
            if i == feature_count {
                rows.push(format!(
                    "{DIM}── {} ────────────────────────────────────────────{RESET}",
                    t("Basic settings", "基本设置")
                ));
            }
            let val = &values[i];
            let display = if i < feature_count {
                format!("{}. {}", i + 1, label)
            } else {
                label.to_string()
            };
            let plain_len = display.chars().count() + val.chars().count();
            let mut line = if i == self.sel {
                format!("{REV} {BOLD}❯ {display}{RESET}")
            } else {
                format!("   {display}")
            };
            let pad = left_w.saturating_sub(plain_len + 3);
            if !val.is_empty() && i != self.sel {
                line.push_str(&format!("{:pad$} {DIM}{val}{RESET}", ""));
            } else if !val.is_empty() {
                line.push_str(&format!("{:pad$} {val}{RESET}", ""));
            }
            line.push_str(&format!(" {DIM}│{RESET} "));
            // right pane: description only for selected item
            if self.sel == i {
                line.push_str(desc);
            }
            rows.push(line);
        }
        let _ = h;
        // pad to height
        while rows.len() < h + 2 {
            rows.push(String::new());
        }
    }

    fn sysinfo_summary(&self) -> String {
        match manager::find("system-info") {
            Some(p) => format!("v{} {}", p.manifest.version, t("installed", "已安装")),
            None => t("not installed", "未安装").to_string(),
        }
    }

    fn render_stress(&self, rows: &mut Vec<String>, w: usize, h: usize) {
        let targets: [(&str, &str); 4] = [
            ("cpu", "CPU"),
            ("gpu", "GPU"),
            ("disk", t("Disk", "磁盘")),
            ("mem", t("Memory", "内存")),
        ];
        let mut push = |i: usize, line: String| {
            if i == self.stress_sel {
                rows.push(format!("{REV} {BOLD}❯ {line}{RESET}"));
            } else {
                rows.push(format!("   {line}"));
            }
        };
        for (i, (id, label)) in targets.iter().enumerate() {
            let mark = if self.stress_targets.iter().any(|x| x == id) {
                format!("{}[x]{}", ok_col(), RESET)
            } else {
                "[ ]".to_string()
            };
            push(i, format!("{mark} {label}"));
        }
        push(
            4,
            format!(
                "{:<12} {BOLD}◀{RESET} {:>3}% {BOLD}▶{RESET}",
                t("Intensity", "强度"),
                self.stress_intensity
            ),
        );
        let dur = if self.stress_duration == 0 {
            t("unlimited", "不限").to_string()
        } else {
            format!("{}s", self.stress_duration)
        };
        push(
            5,
            format!(
                "{:<12} {BOLD}◀{RESET} {:>8} {BOLD}▶{RESET}",
                t("Duration", "时长"),
                dur
            ),
        );
        push(6, format!("[ {} ]", t("Start", "开始")));
        push(7, format!("[ {} ]", t("Stop", "停止")));
        push(8, format!("[ {} ]", t("Back", "返回")));
        rows.push(String::new());
        let budget = (h + 2).saturating_sub(rows.len());
        if let Some(err) = &self.view_error {
            rows.push(format!("{}{}{RESET}", err_col(), err));
            rows.push(format!(
                "{DIM}{}{RESET}",
                format!(
                    "{} rbt plugin install stress-test",
                    t("Install it with:", "可用以下命令安装：")
                )
            ));
            return;
        }
        let Some(view) = &self.view else {
            rows.push(format!("{DIM}{}{RESET}", t("polling plugin…", "正在采集…")));
            return;
        };
        let lines = render_view_lines(view, w, self.paused, self.view_cursor);
        let start = self.scroll.min(lines.len().saturating_sub(1));
        for l in lines.iter().skip(start).take(budget) {
            rows.push(l.clone());
        }
    }

    fn render_view(&self, rows: &mut Vec<String>, w: usize, h: usize) {
        if let Some(err) = &self.view_error {
            let id = match &self.page {
                Page::View(id) => id.clone(),
                _ => "system-info".to_string(),
            };
            rows.push(format!("{}{}{RESET}", err_col(), err));
            rows.push(String::new());
            rows.push(format!(
                "{DIM}{}{RESET}",
                format!(
                    "{} rbt plugin install {id}",
                    t("Install it with:", "可用以下命令安装：")
                )
            ));
            return;
        }
        let Some(view) = &self.view else {
            rows.push(format!("{DIM}{}{RESET}", t("polling plugin…", "正在采集…")));
            return;
        };
        let lines = render_view_lines(view, w, self.paused, self.view_cursor);
        let max_scroll = lines.len().saturating_sub(h);
        let start = self.scroll.min(max_scroll);
        for l in &lines[start..lines.len().min(start + h)] {
            rows.push(l.clone());
        }
    }

    fn render_plugins(&self, rows: &mut Vec<String>, _w: usize, _h: usize) {
        let list = manager::installed();
        let n_installed = list.len();
        let items = self.plugins_items();
        let descs: Vec<String> = list
            .iter()
            .map(|p| {
                format!(
                    "{} ({}){} ({})",
                    p.manifest.description,
                    p.dir.display(),
                    if p.manifest.default {
                        format!(" [{}]", t("default plugin", "默认插件"))
                    } else {
                        String::new()
                    },
                    t("protocol", "协议")
                )
                .replace("(协议)", "") // keep trailing clean when not localized
            })
            .chain([
                t(
                    "Download a plugin package from plugins/index.json, verify sha256, install it",
                    "从 plugins/index.json 下载插件包，校验 sha256 后安装",
                )
                .to_string(),
                t(
                    "Install a local .rbtp plugin package from a file path",
                    "从本地 .rbtp 插件包文件安装",
                )
                .to_string(),
                t(
                    "Remove an installed plugin (requires typing the plugin id)",
                    "卸载已安装插件（必须输入插件 id 确认）",
                )
                .to_string(),
                String::new(),
            ])
            .collect();
        let desc = descs.get(self.sel).cloned().unwrap_or_default();
        for (i, item) in items.iter().enumerate() {
            if i == self.sel {
                rows.push(format!("{REV} {BOLD}❯ {item}{RESET}"));
            } else {
                rows.push(format!("   {item}"));
            }
        }
        let _ = n_installed;
        rows.push(String::new());
        rows.push(format!("{}{RESET}", desc));
    }

    fn render_index(&self, rows: &mut Vec<String>, _w: usize, _h: usize) {
        match &self.index {
            None => rows.push(format!(
                "{DIM}{}{RESET}",
                t("Loading index…", "正在加载索引…")
            )),
            Some(Err(e)) => {
                rows.push(format!("{}{}{RESET}", err_col(), e));
                rows.push(format!(
                    "{DIM}{}{RESET}",
                    t("Press R to retry, Esc to go back", "按 R 重试，Esc 返回")
                ));
            }
            Some(Ok(_)) => {
                let entries = self.index_entries();
                if entries.is_empty() {
                    rows.push(t("(index is empty)", "（索引为空）").to_string());
                }
                for (i, e) in entries.iter().enumerate() {
                    let installed = manager::find(&e.id).is_some();
                    let mark = if installed {
                        format!("{} ", ok_col()) + "●" + RESET
                    } else {
                        "○".to_string()
                    };
                    let line = format!(
                        "{mark} {:<16} {:<8} {}  {}",
                        e.id, e.version, e.name, e.description
                    );
                    if i == self.sel {
                        rows.push(format!("{REV} {BOLD}❯ {line}{RESET}"));
                    } else {
                        rows.push(format!("   {line}"));
                    }
                }
                rows.push(String::new());
                rows.push(format!(
                    "{DIM}{}{RESET}",
                    t(
                        "● installed  ○ not installed — Enter installs the highlighted entry",
                        "● 已安装  ○ 未安装 — 回车安装选中项"
                    )
                ));
            }
        }
    }

    fn render_uninstall(&self, rows: &mut Vec<String>, _w: usize, _h: usize) {
        let list = manager::installed();
        if list.is_empty() {
            rows.push(t("No plugins installed.", "没有已安装的插件。").to_string());
            return;
        }
        for (i, p) in list.iter().enumerate() {
            let line = format!(
                "{:<16} v{:<8} {}{}",
                p.manifest.id,
                p.manifest.version,
                p.manifest.description,
                if p.manifest.default { " [default]" } else { "" }
            );
            if i == self.sel {
                rows.push(format!("{REV} {BOLD}❯ {line}{RESET}"));
            } else {
                rows.push(format!("   {line}"));
            }
        }
        rows.push(String::new());
        rows.push(format!(
            "{DIM}{}{RESET}",
            t(
                "Enter asks for the typed plugin id before uninstalling",
                "回车后需输入插件 id 才会卸载"
            )
        ));
    }

    fn render_update(&self, rows: &mut Vec<String>, _w: usize, _h: usize) {
        rows.push(format!(
            "{} {} v{}",
            t("Current version:", "当前版本："),
            ver::APP_NAME,
            ver::VERSION
        ));
        rows.push(format!(
            "{}: {}",
            t("Update feed", "更新源"),
            settings::load().update_url()
        ));
        rows.push(String::new());
        let items = self.update_items();
        let descs = &items;
        for (i, (label, _)) in items.iter().enumerate() {
            if i == self.sel {
                rows.push(format!("{REV} {BOLD}❯ {label}{RESET}"));
            } else {
                rows.push(format!("   {label}"));
            }
        }
        if let Some((done, total)) = self.update_progress {
            rows.push(String::new());
            let bar_n = (((update::progress_percent(done, total).unwrap_or(0.0) / 100.0) * 24.0)
                .round() as usize)
                .min(24);
            let bar = format!("{}{}", "█".repeat(bar_n), "░".repeat(24 - bar_n));
            let line = format!(
                "{} {} {}",
                t("Downloading", "下载中"),
                bar,
                update::progress_text(done, total)
            );
            rows.push(format!("{}{}{RESET}", accent(), line));
        }
        if let Some(x) = &self.update_result {
            rows.push(String::new());
            for l in x.lines() {
                rows.push(l.to_string());
            }
        }
        rows.push(String::new());
        if let Some((_, d)) = descs.get(self.sel) {
            rows.push(format!("{DIM}{d}{RESET}"));
        }
    }

    fn render_logs(&self, rows: &mut Vec<String>, w: usize, h: usize) {
        let total = self.logs.len();
        let skip = self.scroll.min(total);
        let take = total.saturating_sub(skip).min(h);
        rows.push(format!(
            "{DIM}{} {} · {}: {}{RESET}",
            t("log file:", "日志文件："),
            rainbow_core::paths::logs_dir().display(),
            t("entries", "条数"),
            total
        ));
        for e in self.logs.iter().skip(skip).take(take) {
            let mut line = audit::format_line(e);
            if line.chars().count() > w {
                line = line.chars().take(w.saturating_sub(1)).collect();
            }
            let col = if e.result == "error" || e.result == "refused" {
                err_col()
            } else if e.result == "cancelled" {
                warn_col()
            } else {
                String::new()
            };
            rows.push(format!("{col}{line}{RESET}"));
        }
        if total == 0 {
            rows.push(t("(no log entries yet)", "（暂无日志）").to_string());
        }
    }

    fn render_about(&self, rows: &mut Vec<String>, _w: usize, _h: usize) {
        for (r, line) in branding::LOGO.lines().enumerate() {
            let mut s = String::new();
            for (c, ch) in line.chars().enumerate() {
                if ch == ' ' {
                    s.push(' ');
                } else {
                    let (rr, gg, bb) = RAIN[(r + c) % 7];
                    s.push_str(&format!("{}{ch}", rgb(rr, gg, bb)));
                }
            }
            rows.push(format!("{s}{RESET}"));
        }
        rows.push(String::new());
        rows.push(format!("{BOLD}{} v{}{RESET}", ver::APP_NAME, ver::VERSION));
        rows.push(format!("{}: {}", t("Author", "作者"), ver::AUTHOR));
        rows.push(format!("{}: {}", t("Repository", "仓库"), ver::REPO_URL));
        rows.push(format!(
            "{}: {}",
            t("Data directory", "数据目录"),
            rainbow_core::paths::data_dir().display()
        ));
        rows.push(format!(
            "{}: {} / {} {}",
            t("Plugins", "插件"),
            manager::installed().len(),
            t("bundled packages", "个内置包"),
            manager::bundled_packages().len()
        ));
        rows.push(format!(
            "{}: {}",
            t("Language", "语言"),
            format!(
                "{} (RBST_LANG=zh|en)",
                if i18n::is_zh() { "中文" } else { "English" }
            )
        ));
    }
}

impl ConfirmState {
    #[allow(dead_code)]
    fn req_token_placeholder(&self) -> String {
        match &self.req {
            Requirement::Typed(tok) => format!("{BOLD}{}{RESET}", tok.clone()),
            _ => String::new(),
        }
    }
}

/// Render a `View` to ANSI lines (neofetch-like coloured labels + bars).
fn render_view_lines(view: &View, w: usize, dim: bool, cursor: usize) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("{BOLD}{}{}{RESET}", accent(), view.title));
    if !view.items.is_empty() {
        lines.push(String::new());
        for (i, it) in view.items.iter().enumerate() {
            let label = if it.detail.is_empty() {
                it.label.clone()
            } else {
                format!("{:<36} {}", it.label, it.detail)
            };
            if i == cursor {
                lines.push(format!("{REV} {BOLD}❯ {label}{RESET}"));
            } else {
                lines.push(format!("   {label}"));
            }
        }
    }
    if !view.actions.is_empty() {
        lines.push(String::new());
        let hints: Vec<String> = view
            .actions
            .iter()
            .map(|a| {
                format!(
                    "[{}] {}",
                    if a.key.is_empty() {
                        a.id.to_uppercase()
                    } else {
                        a.key.to_uppercase()
                    },
                    a.label
                )
            })
            .collect();
        lines.push(format!("{DIM}{}{RESET}", hints.join("   ")));
    }
    for sec in &view.sections {
        lines.push(String::new());
        lines.push(format!("{BOLD}{}▌ {}{RESET}", warn_col(), sec.title));
        let label_w = sec
            .rows
            .iter()
            .map(|r| r.label.chars().count())
            .chain(sec.meters.iter().map(|m| m.label.chars().count()))
            .max()
            .unwrap_or(0)
            .min(22);
        for row in &sec.rows {
            let mut line = format!(
                "{}{:<w$}{RESET}  {}",
                ok_col(),
                row.label,
                row.value,
                w = label_w
            );
            if !row.note.is_empty() {
                line.push_str(&format!("  {DIM}({}){RESET}", row.note));
            }
            lines.push(line);
        }
        for m in &sec.meters {
            let frac = m.fraction();
            let bar_w = 22usize.min(w.saturating_sub(label_w + 30)).max(8);
            let filled = (frac * bar_w as f32).round() as usize;
            let (rr, gg, bb) = if frac > 0.9 {
                (0xff, 0x2d, 0x55)
            } else if frac > 0.75 {
                (0xff, 0x95, 0x00)
            } else {
                (0x34, 0xc7, 0x59)
            };
            let bar = format!(
                "{}{}{}{}{RESET}",
                rgb(rr, gg, bb),
                "█".repeat(filled),
                DIM,
                "░".repeat(bar_w - filled)
            );
            lines.push(format!(
                "{}{:<w$}{RESET}  {}  {}",
                ok_col(),
                m.label,
                bar,
                m.default_text(),
                w = label_w
            ));
        }
    }
    // ---- charts (sparklines) ----
    for c in &view.charts {
        lines.push(String::new());
        let unit = if c.unit.is_empty() {
            String::new()
        } else {
            format!(" [{}]", c.unit)
        };
        lines.push(format!("{BOLD}{}▌ {}{unit}{RESET}", accent(), c.title));
        let spark_w = w.saturating_sub(52).clamp(16, 60);
        for s in &c.series {
            let col = if s.color.len() == 7 && s.color.starts_with('#') {
                let r = u8::from_str_radix(&s.color[1..3], 16).unwrap_or(0x32);
                let g = u8::from_str_radix(&s.color[3..5], 16).unwrap_or(0xad);
                let b = u8::from_str_radix(&s.color[5..7], 16).unwrap_or(0xe6);
                rgb(r, g, b)
            } else {
                accent()
            };
            let mut line = format!("  {col}{:<10}{RESET} ", s.name);
            line.push_str(&format!("{col}{}{RESET}", s.sparkline(spark_w)));
            if let Some(v) = s.last() {
                line.push_str(&format!("  {DIM}last {v:.1}{RESET}"));
            }
            if let Some((lo, hi)) = s.min_max() {
                line.push_str(&format!("  {DIM}min {lo:.1} max {hi:.1}{RESET}"));
            }
            lines.push(line);
        }
    }
    if !view.lines.is_empty() {
        lines.push(String::new());
        for l in &view.lines {
            lines.push(l.clone());
        }
    }
    if dim {
        let _ = dim;
    }
    lines
}

/// Display width of one char in terminal cells (CJK/fullwidth/emoji = 2).
fn char_cells(c: char) -> usize {
    let u = c as u32;
    if u < 0x20 || (0x7f..0xa0).contains(&u) {
        return 0;
    }
    if (0x1100..=0x115f).contains(&u)
        || (0x2e80..=0xa4cf).contains(&u)
        || (0xac00..=0xd7a3).contains(&u)
        || (0xf900..=0xfaff).contains(&u)
        || (0xfe30..=0xfe4f).contains(&u)
        || (0xff00..=0xff60).contains(&u)
        || (0xffe0..=0xffe6).contains(&u)
        || (0x1f300..=0x1f64f).contains(&u)
        || (0x1f900..=0x1f9ff).contains(&u)
        || (0x20000..=0x3fffd).contains(&u)
    {
        2
    } else {
        1
    }
}

/// Clamp one rendered row to `max_cells` terminal cells, copying ANSI SGR/CSI
/// sequences without counting them and closing any open style with a reset.
fn truncate_cells(line: &str, max_cells: usize) -> String {
    let mut out = String::with_capacity(line.len());
    let mut used = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            if let Some(n) = chars.next() {
                out.push(n);
                if n == '[' {
                    while let Some(x) = chars.next() {
                        out.push(x);
                        if ('@'..='~').contains(&x) {
                            break;
                        }
                    }
                } else if n == ']' {
                    while let Some(x) = chars.next() {
                        out.push(x);
                        if x == '\x07' {
                            break;
                        }
                        if x == '\x1b' && chars.peek() == Some(&'\\') {
                            out.push(chars.next().unwrap());
                            break;
                        }
                    }
                }
            }
            continue;
        }
        let cw = char_cells(c);
        if used + cw > max_cells {
            out.push_str(RESET);
            return out;
        }
        out.push(c);
        used += cw;
    }
    out
}

pub fn run() -> i32 {
    if !std::io::stdout().is_terminal() {
        eprintln!(
            "{}",
            t(
                "stdout is not a terminal — use `rbt --help` or a subcommand like `rbt sysinfo`",
                "stdout 不是终端 — 请用 `rbt --help` 或子命令，例如 `rbt sysinfo`"
            )
        );
        return 1;
    }
    rainbow_core::plugin::manager::ensure_bundled("cli-tui");
    let mut app = App::new();
    match app.run() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("tui error: {e}");
            1
        }
    }
}
