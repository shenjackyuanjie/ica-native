//! ica-native 的界面与协议实现。
//!
//! 桌面入口和 OpenHarmony 壳共用同一套 `Chat` 状态与 CPUI 视图；平台差异只
//! 放在窗口生命周期、托盘和媒体设备等边界，不复制消息渲染逻辑。

pub mod app;
pub mod bridge;
pub mod chat;
pub mod directory;
pub mod features;
pub mod media;
pub mod model;
pub mod preferences;

pub use ica_config::chat_groups;
pub use ica_core as ica;
pub use ica_core::StopGetter;

pub mod desktop_entry;

pub use desktop_entry::App;
pub use desktop_entry::{options_with, startup_options};
