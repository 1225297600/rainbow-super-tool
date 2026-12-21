//! Background worker thread: the only place that touches plugin processes and
//! the network. UI sends `Cmd`, receives `Msg` — same shape as scan-app.

use rainbow_core::audit;
use rainbow_core::plugin::{index as pindex, manager, IndexEntry, PluginProc};
use rainbow_core::settings::Settings;
use rainbow_core::update;
use rainbow_core::view::View;
use serde_json::json;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub enum Cmd {
    Subscribe(Option<String>),
    PollNow,
    RefreshPlugins,
    RefreshIndex,
    InstallPlugin(String),
    UninstallPlugin(String),
    PluginAction {
        id: String,
        name: String,
        arg: serde_json::Value,
    },
    ReloadLogs,
    CheckUpdate,
    DownloadUpdate,
    SetRefreshMs(u64),
}

pub enum Msg {
    View(Result<View, String>),
    Plugins(Vec<manager::InstalledPlugin>),
    Index(Result<Vec<IndexEntry>, String>),
    Logs(Vec<audit::Entry>),
    Installed(String),
    Uninstalled(String),
    ActionResult {
        name: String,
        result: Result<serde_json::Value, String>,
    },
    UpdateChecked(Result<update::Check, String>),
    UpdateDownloaded(Result<String, String>),
    Error(String),
}

fn poll_params(plugin_count: usize) -> serde_json::Value {
    json!({
        "lang": if rainbow_core::i18n::is_zh() { "zh" } else { "en" },
        "toolbox_version": rainbow_core::version::VERSION,
        "data_dir": rainbow_core::paths::data_dir().display().to_string(),
        "installed_plugins": plugin_count,
    })
}

struct Worker {
    tx: Sender<Msg>,
    settings: Settings,
    proc: Option<(String, PluginProc)>,
    subscribed: Option<String>,
    last_poll: Option<Instant>,
}

impl Worker {
    /// Make sure `self.proc` is the process for plugin `id`.
    fn ensure_proc(&mut self, id: &str) -> Result<(), String> {
        let have = matches!(&self.proc, Some((cur, _)) if cur == id);
        if have {
            return Ok(());
        }
        self.proc = None;
        let p = manager::find(id).ok_or_else(|| {
            rainbow_core::i18n::t("plugin is not installed", "插件未安装").to_string()
        })?;
        let manifest = rainbow_core::PluginManifest::load(&p.dir)?;
        let pr = PluginProc::spawn(&p.dir, &manifest)?;
        self.proc = Some((id.to_string(), pr));
        Ok(())
    }

    fn poll(&mut self) {
        let Some(id) = self.subscribed.clone() else {
            return;
        };
        let count = manager::installed().len();
        if let Err(e) = self.ensure_proc(&id) {
            let _ = self.tx.send(Msg::View(Err(e)));
            self.last_poll = Some(Instant::now());
            return;
        }
        if let Some((_, proc)) = &mut self.proc {
            let res = proc.poll_view(poll_params(count));
            let _ = self.tx.send(Msg::View(res));
        }
        self.last_poll = Some(Instant::now());
    }

    fn handle(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Subscribe(id) => {
                self.subscribed = id;
                self.last_poll = None;
                if self.subscribed.is_some() {
                    self.poll();
                } else if let Some((_, mut p)) = self.proc.take() {
                    p.shutdown();
                }
            }
            Cmd::PollNow => self.poll(),
            Cmd::RefreshPlugins => {
                let _ = self.tx.send(Msg::Plugins(manager::installed()));
            }
            Cmd::RefreshIndex => {
                let r = pindex::fetch(&self.settings).map(|i| i.plugins);
                let _ = self.tx.send(Msg::Index(r));
            }
            Cmd::InstallPlugin(id) => {
                match pindex::install_from_index(&self.settings, &id, "gui") {
                    Ok(m) => {
                        let _ = self.tx.send(Msg::Installed(m.id));
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::Error(e));
                    }
                }
                let _ = self.tx.send(Msg::Plugins(manager::installed()));
            }
            Cmd::UninstallPlugin(id) => match manager::uninstall(&id, "gui") {
                Ok(()) => {
                    if self.subscribed.as_deref() == Some(id.as_str()) {
                        self.subscribed = None;
                        self.proc = None;
                    }
                    let _ = self.tx.send(Msg::Uninstalled(id));
                }
                Err(e) => {
                    let _ = self.tx.send(Msg::Error(e));
                }
            },
            Cmd::PluginAction { id, name, arg } => {
                let audit_action = match name.as_str() {
                    "start" => "stress.start",
                    "stop" => "stress.stop",
                    _ => "plugin.action",
                };
                let result = self.ensure_proc(&id).and_then(|_| {
                    self.proc
                        .as_mut()
                        .map(|(_, p)| p.action(&name, arg))
                        .unwrap_or_else(|| Err("plugin not running".into()))
                });
                match &result {
                    Ok(v) => {
                        let detail = serde_json::to_string(v).unwrap_or_default();
                        audit::log("gui", audit_action, &id, "ok", &detail);
                    }
                    Err(e) => {
                        audit::log("gui", audit_action, &id, "error", e);
                    }
                }
                let _ = self.tx.send(Msg::ActionResult { name, result });
                let _ = self.tx.send(Msg::Logs(audit::tail(500)));
                if self.subscribed.is_some() {
                    self.poll();
                }
            }
            Cmd::ReloadLogs => {
                let _ = self.tx.send(Msg::Logs(audit::tail(500)));
            }
            Cmd::CheckUpdate => {
                let r = update::check(&self.settings);
                let _ = self.tx.send(Msg::UpdateChecked(r));
            }
            Cmd::DownloadUpdate => {
                let r = update::fetch(&self.settings)
                    .and_then(|info| update::download(&info, "gui"))
                    .map(|p| p.display().to_string());
                let _ = self.tx.send(Msg::UpdateDownloaded(r));
            }
            Cmd::SetRefreshMs(ms) => {
                self.settings.refresh_ms = ms;
                let _ = rainbow_core::settings::save(&self.settings);
            }
        }
        true
    }
}

pub fn spawn(
    rx: Receiver<Cmd>,
    tx: Sender<Msg>,
    settings: Settings,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut w = Worker {
            tx,
            settings,
            proc: None,
            subscribed: None,
            last_poll: None,
        };
        loop {
            let refresh_ms = if w.subscribed.as_deref() == Some("stress-test") {
                1000
            } else {
                w.settings.refresh()
            };
            let refresh = Duration::from_millis(refresh_ms);
            let wait = match (&w.subscribed, w.last_poll) {
                (Some(_), Some(t)) => refresh
                    .saturating_sub(t.elapsed())
                    .min(Duration::from_millis(200)),
                _ => Duration::from_millis(200),
            };
            match rx.recv_timeout(wait) {
                Ok(cmd) => {
                    w.handle(cmd);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if w.subscribed.is_some() {
                let refresh_ms = if w.subscribed.as_deref() == Some("stress-test") {
                    1000
                } else {
                    w.settings.refresh()
                };
                let due = w
                    .last_poll
                    .map(|t| t.elapsed() >= Duration::from_millis(refresh_ms))
                    .unwrap_or(true);
                if due {
                    w.poll();
                }
            }
        }
        if let Some((_, mut p)) = w.proc.take() {
            p.shutdown();
        }
    })
}
