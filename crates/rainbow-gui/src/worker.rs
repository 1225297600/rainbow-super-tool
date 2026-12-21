//! Background worker thread: owns plugin processes and network calls.
//! Network work runs on detached threads so slow/unreachable endpoints never
//! block plugin polling or UI commands.

use rainbow_core::audit;
use rainbow_core::plugin::{index as pindex, manager, IndexEntry, PluginProc};
use rainbow_core::settings::Settings;
use rainbow_core::update;
use rainbow_core::view::View;
use serde_json::json;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub enum Cmd {
    Subscribe(String),
    Unsubscribe(String),
    PollNow(Option<String>),
    RefreshPlugins,
    RefreshIndex,
    InstallPlugin(String),
    InstallPluginFile(String),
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
    View(String, Result<View, String>),
    Plugins(Vec<manager::InstalledPlugin>),
    Index(Result<Vec<IndexEntry>, String>),
    Logs(Vec<audit::Entry>),
    Installed(String),
    Uninstalled(String),
    ActionResult {
        id: String,
        name: String,
        result: Result<serde_json::Value, String>,
    },
    UpdateChecked(Result<update::Check, String>),
    UpdateProgress {
        done: u64,
        total: Option<u64>,
    },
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

/// stress-test polls at a fixed 1 s cadence; other plugins use the setting.
fn interval_ms(id: &str, settings: &Settings) -> u64 {
    if id == "stress-test" {
        1000
    } else {
        settings.refresh()
    }
}

struct Sub {
    proc: PluginProc,
    last_poll: Option<Instant>,
}

struct Worker {
    tx: Sender<Msg>,
    settings: Settings,
    subs: HashMap<String, Sub>,
}

impl Worker {
    fn ensure_sub(&mut self, id: &str) -> Result<(), String> {
        if self.subs.contains_key(id) {
            return Ok(());
        }
        let p = manager::find(id).ok_or_else(|| {
            rainbow_core::i18n::t("plugin is not installed", "插件未安装").to_string()
        })?;
        let manifest = rainbow_core::PluginManifest::load(&p.dir)?;
        let proc = PluginProc::spawn(&p.dir, &manifest)?;
        self.subs.insert(
            id.to_string(),
            Sub {
                proc,
                last_poll: None,
            },
        );
        Ok(())
    }

    fn poll_id(&mut self, id: &str) {
        let count = manager::installed().len();
        if let Err(e) = self.ensure_sub(id) {
            let _ = self.tx.send(Msg::View(id.to_string(), Err(e)));
            return;
        }
        if let Some(sub) = self.subs.get_mut(id) {
            let res = sub.proc.poll_view(poll_params(count));
            sub.last_poll = Some(Instant::now());
            let _ = self.tx.send(Msg::View(id.to_string(), res));
        }
    }

    fn poll_due(&mut self) {
        let ids: Vec<String> = self.subs.keys().cloned().collect();
        for id in ids {
            let due = match self.subs.get(&id).and_then(|s| s.last_poll) {
                Some(t) => t.elapsed() >= Duration::from_millis(interval_ms(&id, &self.settings)),
                None => true,
            };
            if due {
                self.poll_id(&id);
            }
        }
    }

    fn next_wait(&self) -> Duration {
        let mut wait = Duration::from_millis(200);
        for (id, sub) in &self.subs {
            let ms = interval_ms(id, &self.settings);
            let left = match sub.last_poll {
                Some(t) => Duration::from_millis(ms).saturating_sub(t.elapsed()),
                None => Duration::from_millis(0),
            };
            wait = wait.min(left).min(Duration::from_millis(200));
        }
        wait.max(Duration::from_millis(20))
    }

    fn shutdown_sub(&mut self, id: &str) {
        if let Some(mut s) = self.subs.remove(id) {
            s.proc.shutdown();
            drop(s);
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Subscribe(id) => {
                // Fresh window / reopen: drop any stale process first.
                self.shutdown_sub(&id);
                self.poll_id(&id);
            }
            Cmd::Unsubscribe(id) => self.shutdown_sub(&id),
            Cmd::PollNow(Some(id)) => self.poll_id(&id),
            Cmd::PollNow(None) => {
                let ids: Vec<String> = self.subs.keys().cloned().collect();
                for id in ids {
                    self.poll_id(&id);
                }
            }
            Cmd::RefreshPlugins => {
                let _ = self.tx.send(Msg::Plugins(manager::installed()));
            }
            Cmd::RefreshIndex => {
                let settings = self.settings.clone();
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let r = pindex::fetch(&settings).map(|i| i.plugins);
                    let _ = tx.send(Msg::Index(r));
                });
            }
            Cmd::InstallPlugin(id) => {
                let settings = self.settings.clone();
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    match pindex::install_from_index(&settings, &id, "gui") {
                        Ok(m) => {
                            let _ = tx.send(Msg::Installed(m.id));
                        }
                        Err(e) => {
                            let _ = tx.send(Msg::Error(e));
                        }
                    }
                    let _ = tx.send(Msg::Plugins(manager::installed()));
                });
            }
            Cmd::InstallPluginFile(path) => {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    match manager::install_from_file(std::path::Path::new(&path), "gui") {
                        Ok(m) => {
                            let _ = tx.send(Msg::Installed(m.id));
                        }
                        Err(e) => {
                            let _ = tx.send(Msg::Error(e));
                        }
                    }
                    let _ = tx.send(Msg::Plugins(manager::installed()));
                });
            }
            Cmd::UninstallPlugin(id) => {
                // Stop the plugin process before deleting its files.
                self.shutdown_sub(&id);
                match manager::uninstall(&id, "gui") {
                    Ok(()) => {
                        let _ = self.tx.send(Msg::Uninstalled(id));
                    }
                    Err(e) => {
                        let _ = self.tx.send(Msg::Error(e));
                    }
                }
            }
            Cmd::PluginAction { id, name, arg } => {
                let audit_action = match name.as_str() {
                    "start" => "stress.start",
                    "stop" => "stress.stop",
                    _ => "plugin.action",
                };
                let result = self
                    .ensure_sub(&id)
                    .and_then(|_| match self.subs.get_mut(&id) {
                        Some(s) => s.proc.action(&name, arg),
                        None => Err("plugin not running".into()),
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
                let _ = self.tx.send(Msg::ActionResult {
                    id: id.clone(),
                    name,
                    result,
                });
                let _ = self.tx.send(Msg::Logs(audit::tail(500)));
                if self.subs.contains_key(&id) {
                    self.poll_id(&id);
                }
            }
            Cmd::ReloadLogs => {
                let _ = self.tx.send(Msg::Logs(audit::tail(500)));
            }
            Cmd::CheckUpdate => {
                let settings = self.settings.clone();
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let r = update::check(&settings);
                    let _ = tx.send(Msg::UpdateChecked(r));
                });
            }
            Cmd::DownloadUpdate => {
                let settings = self.settings.clone();
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let txp = tx.clone();
                    let mut last = 0u64;
                    let mut cb = |done: u64, total: Option<u64>| {
                        if done - last >= 128 * 1024 || total == Some(done) || last == 0 {
                            last = done;
                            let _ = txp.send(Msg::UpdateProgress { done, total });
                        }
                    };
                    let _ = tx.send(Msg::UpdateProgress {
                        done: 0,
                        total: None,
                    });
                    let r = update::fetch(&settings).and_then(|info| {
                        update::download_with_progress(&info, "gui", &mut cb)
                            .map(|p| p.display().to_string())
                    });
                    let _ = tx.send(Msg::UpdateDownloaded(r));
                });
            }
            Cmd::SetRefreshMs(ms) => {
                self.settings.refresh_ms = ms;
                let _ = rainbow_core::settings::save(&self.settings);
            }
        }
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
            subs: HashMap::new(),
        };
        loop {
            match rx.recv_timeout(w.next_wait()) {
                Ok(cmd) => w.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            w.poll_due();
        }
        let ids: Vec<String> = w.subs.keys().cloned().collect();
        for id in ids {
            w.shutdown_sub(&id);
        }
    })
}
