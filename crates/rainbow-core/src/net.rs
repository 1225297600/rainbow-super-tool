//! Blocking HTTP GET helper (ureq + rustls, no system OpenSSL needed).
//!
//! Proxy: `RBST_PROXY` > `HTTPS_PROXY`/`https_proxy` > `ALL_PROXY`/`all_proxy`
//! > `HTTP_PROXY`/`http_proxy`. (ureq's own `try_proxy_from_env` is off unless
//! its `proxy-from-env` feature is enabled, so we read the variables here and
//! hand the proxy to the agent explicitly — otherwise every request goes
//! direct and dies with a timeout on hosts where GitHub is only reachable
//! through a local proxy.)
//!
//! Transient failures (timeout / EAGAIN / connection reset) are retried once
//! and reported with an actionable message instead of a bare OS error: on
//! Linux a read timeout surfaces as `Resource temporarily unavailable (os error 11)`.

use std::io::Read;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Pick the proxy URL from the environment (first non-empty wins).
pub fn proxy_from_env() -> Option<String> {
    for key in [
        "RBST_PROXY",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ] {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim().to_string();
            if !v.is_empty() {
                return Some(v);
            }
        }
    }
    None
}

fn build_agent(proxy: Option<&str>) -> ureq::Agent {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout_read(READ_TIMEOUT)
        .timeout_write(WRITE_TIMEOUT);
    if let Some(p) = proxy {
        match ureq::Proxy::new(p) {
            Ok(px) => builder = builder.proxy(px),
            Err(e) => eprintln!("warning: ignoring invalid proxy {p:?}: {e}"),
        }
    }
    builder.build()
}

fn is_transient_text(s: &str) -> bool {
    let low = s.to_lowercase();
    low.contains("timed out")
        || low.contains("resource temporarily unavailable")
        || low.contains("would block")
        || low.contains("os error 11")
        || low.contains("connection reset")
        || low.contains("connection refused")
        || low.contains("network is unreachable")
        || low.contains("temporarily failure")
}

fn describe(url: &str, e: &ureq::Error, proxy: Option<&str>) -> String {
    let raw = e.to_string();
    if is_transient_text(&raw) {
        let via = match proxy {
            Some(p) => format!("proxy {p}"),
            None => "direct (no proxy set)".to_string(),
        };
        format!(
            "network timeout/unreachable for {url} via {via}: {raw}\n\
             hint: check the network, or set a proxy: export HTTPS_PROXY=http://127.0.0.1:7897 \
             (or add `proxy = \"http://127.0.0.1:7897\"` to settings.toml). \
             Endpoints can be overridden with RBST_INDEX_URL / RBST_UPDATE_URL."
        )
    } else {
        format!("GET {url}: {raw}")
    }
}

fn attempt_get(
    url: &str,
    agent: &ureq::Agent,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, ureq::Error> {
    let resp = agent
        .get(url)
        .set("User-Agent", "rainbow-super-tool")
        .call()?;
    let total = resp
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok());
    let mut reader = resp.into_reader().take(64 * 1024 * 1024);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    let mut done = 0u64;
    let mut last_report = 0u64;
    progress(0, total);
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        done += n as u64;
        if done - last_report >= 128 * 1024 || total == Some(done) {
            progress(done, total);
            last_report = done;
        }
    }
    progress(done, total);
    Ok(buf)
}

/// GET with progress callback (`done_bytes`, `total_bytes` if Content-Length known).
pub fn get_bytes_with_progress(
    url: &str,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, String> {
    let proxy = proxy_from_env();
    let agent = build_agent(proxy.as_deref());
    match attempt_get(url, &agent, progress) {
        Ok(v) => Ok(v),
        Err(e) => {
            let first = describe(url, &e, proxy.as_deref());
            // retry once for transient transport errors (fresh agent, 1s backoff)
            if is_transient_text(&e.to_string()) {
                std::thread::sleep(Duration::from_secs(1));
                let agent = build_agent(proxy.as_deref());
                return attempt_get(url, &agent, progress)
                    .map_err(|e2| describe(url, &e2, proxy.as_deref()));
            }
            Err(first)
        }
    }
}

pub fn get_bytes(url: &str) -> Result<Vec<u8>, String> {
    get_bytes_with_progress(url, &mut |_, _| {})
}

pub fn get_text(url: &str) -> Result<String, String> {
    let bytes = get_bytes(url)?;
    String::from_utf8(bytes).map_err(|e| format!("GET {url}: invalid utf-8: {e}"))
}

pub fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    let text = get_text(url)?;
    serde_json::from_str(&text).map_err(|e| format!("GET {url}: bad JSON: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_detection_covers_linux_timeout_errno() {
        assert!(is_transient_text(
            "https://x: Network Error: Resource temporarily unavailable (os error 11)"
        ));
        assert!(is_transient_text("timed out reading response"));
        assert!(!is_transient_text("status code 404"));
    }
}
