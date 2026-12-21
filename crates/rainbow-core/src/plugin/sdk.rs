//! Plugin-side helper: read line-delimited JSON requests from stdin, write
//! responses to stdout. Used by the plugin binaries so the wire protocol has
//! exactly one implementation.

use serde_json::{json, Value};
use std::io::{BufRead, Write};

pub trait Handler {
    fn handle(&mut self, method: &str, params: Value) -> Result<Value, String>;
    /// Return false to stop the serve loop (after `shutdown`).
    fn should_exit(&self) -> bool {
        false
    }
}

/// Serve until stdin closes or `shutdown`. Never panics on bad input lines.
pub fn serve<H: Handler>(h: &mut H) {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(line) {
            Ok(req) => {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let method = req
                    .get("method")
                    .and_then(|m| m.as_str())
                    .unwrap_or("")
                    .to_string();
                let params = req.get("params").cloned().unwrap_or(Value::Null);
                match h.handle(&method, params) {
                    Ok(result) => json!({"id": id, "ok": true, "result": result}),
                    Err(e) => json!({"id": id, "ok": false, "error": e}),
                }
            }
            Err(e) => json!({"id": null, "ok": false, "error": format!("bad request: {e}")}),
        };
        if writeln!(out, "{resp}").and_then(|_| out.flush()).is_err() {
            break;
        }
        if h.should_exit() {
            break;
        }
    }
}
