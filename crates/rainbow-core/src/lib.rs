//! Rainbow Super Tool core.
//!
//! 核心只做「宿主」该做的事：插件管理（外部进程 + stdio JSON-RPC）、操作日志、
//! 破坏性操作二次确认、设置/路径、更新检查。具体功能（包括系统信息）都是插件。

pub mod ansi;
pub mod audit;
pub mod branding;
pub mod confirm;
pub mod i18n;
pub mod net;
pub mod paths;
pub mod plugin;
pub mod settings;
pub mod update;
pub mod util;
pub mod version;
pub mod view;

pub use plugin::{PluginManifest, PluginProc};
