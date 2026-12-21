//! Long-lived plugin process speaking line-delimited JSON over stdin/stdout.
//!
//! Host -> plugin:  {"id": 1, "method": "poll", "params": {...}}
//! plugin -> host:  {"id": 1, "ok": true, "result": {...}}
//!                  {"id": 1, "ok": false, "error": "..."}
//!
//! Methods: `describe`, `poll`, `action`, `shutdown`.
//! The process is kept alive between polls so stateful plugins (rate
//! calculations, caches) work without paying a re-spawn per tick.

use super::manifest::PluginManifest;
use crate::view::View;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

pub struct PluginProc {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
    next_id: u64,
    id: String,
}

impl PluginProc {
    pub fn spawn(dir: &Path, manifest: &PluginManifest) -> Result<Self, String> {
        manifest.validate()?;
        let exe = manifest.exec_path(dir);
        if !exe.exists() {
            return Err(format!("plugin executable not found: {}", exe.display()));
        }
        let mut cmd = Command::new(&exe);
        cmd.current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", exe.display()))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                match line {
                    Ok(l) => {
                        if tx.send(l).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            rx,
            next_id: 1,
            id: manifest.id.clone(),
        })
    }

    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({"id": id, "method": method, "params": params});
        let line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
        self.stdin
            .write_all(line.as_bytes())
            .and_then(|_| self.stdin.write_all(b"\n"))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("plugin {}: write failed: {e}", self.id))?;
        loop {
            let resp_line = self
                .rx
                .recv_timeout(REQUEST_TIMEOUT)
                .map_err(|_| format!("plugin {}: timeout waiting for {method}", self.id))?;
            let resp: Value = serde_json::from_str(&resp_line)
                .map_err(|e| format!("plugin {}: bad response '{resp_line}': {e}", self.id))?;
            if resp.get("id").and_then(|v| v.as_u64()) != Some(id) {
                continue; // stale / notification line
            }
            if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                return Ok(resp.get("result").cloned().unwrap_or(Value::Null));
            }
            let err = resp
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown plugin error");
            return Err(format!("plugin {}: {err}", self.id));
        }
    }

    pub fn describe(&mut self) -> Result<Value, String> {
        self.request("describe", json!({}))
    }

    pub fn poll_view(&mut self, params: Value) -> Result<View, String> {
        let v = self.request("poll", params)?;
        serde_json::from_value::<View>(v).map_err(|e| format!("plugin {}: bad view: {e}", self.id))
    }

    pub fn action(&mut self, name: &str, arg: Value) -> Result<Value, String> {
        self.request("action", json!({"name": name, "arg": arg}))
    }

    pub fn shutdown(&mut self) {
        let _ = self.request("shutdown", json!({}));
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for PluginProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
