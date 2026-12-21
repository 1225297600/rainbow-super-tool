//! Product identity — the single source for names printed anywhere.

pub const APP_NAME: &str = "Rainbow Super Tool";
pub const APP_ID: &str = "rainbow-super-tool";
pub const BIN_GUI: &str = "rainbow-super-tool";
pub const BIN_CLI: &str = "rbt";
pub const AUTHOR: &str = "zzl+why";
pub const REPO_URL: &str = "https://github.com/1225297600/rainbow-super-tool";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Plugin wire-protocol version. A plugin whose manifest says anything else is
/// refused at install/load time instead of failing in a confusing way later.
pub const PROTOCOL: u32 = 2;
