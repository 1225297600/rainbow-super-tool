//! Plugin system (scheme B): an external executable + `plugin.toml` + JSON-RPC
//! over stdio. Versioned by `protocol = 2` (older protocol 1 plugins are rejected).

pub mod index;
pub mod manager;
pub mod manifest;
pub mod runtime;
pub mod sdk;

pub use index::{IndexEntry, PluginIndex};
pub use manager::InstalledPlugin;
pub use manifest::PluginManifest;
pub use runtime::PluginProc;
