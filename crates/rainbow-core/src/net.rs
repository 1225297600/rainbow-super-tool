//! Blocking HTTP GET helper (ureq + rustls, so no OpenSSL on Windows).

use std::io::Read;
use std::time::Duration;

pub fn get_bytes(url: &str) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", "rainbow-super-tool")
        .call()
        .map_err(|e| format!("GET {url}: {e}"))?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(64 * 1024 * 1024)
        .read_to_end(&mut buf)
        .map_err(|e| format!("GET {url}: {e}"))?;
    Ok(buf)
}

pub fn get_text(url: &str) -> Result<String, String> {
    let bytes = get_bytes(url)?;
    String::from_utf8(bytes).map_err(|e| format!("GET {url}: invalid utf-8: {e}"))
}

pub fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    let text = get_text(url)?;
    serde_json::from_str(&text).map_err(|e| format!("GET {url}: bad JSON: {e}"))
}
