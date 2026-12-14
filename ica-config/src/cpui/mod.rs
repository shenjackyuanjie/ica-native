//! CPUI 偏好数据与旧版配置映射。
//!
//! 本模块只保存纯数据类型、默认值、serde 兼容规则与纯逻辑方法；依赖 CPUI 控件
//! （主题、字号快捷键、设置提交）的界面方法留在 CPUI 的扩展 trait 中。
//! `IcaCfg::cpui` 用 `[cpui.demo]` 与 `[cpui.bridge]` 两段分别保存演示/离线与
//! 连接模式的偏好；两段都缺失时 CPUI 才回退到旧顶层字段或旧 JSON 迁移。

#[cfg(test)]
mod tests;

use crate::IcaCfg;
use crate::RelationNetworkSetting;
use crate::appearance::MessageSendKey;
use serde::{Deserialize, Serialize};

/// CPUI 专属配置段；每段对应一份独立的偏好快照。
///
/// 使用 `Option<Settings>` 区分「TOML 没有该模式段」与「已显式保存默认值」：
/// 前者允许一次性旧 JSON 迁移或旧顶层字段映射，后者始终优先且不会被覆盖。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CpuiConfig {
    /// 离线演示 / 只读模式的偏好。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub demo: Option<Settings>,
    /// 连接 Bridge 模式的偏好。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bridge: Option<Settings>,
}

impl CpuiConfig {
    /// 两个模式都没有保存过偏好时为空，序列化整份配置时不写出空的 `[cpui]` 段。
    pub fn is_empty(&self) -> bool {
        self.demo.is_none() && self.bridge.is_none()
    }

    /// 按是否连接读取对应模式的已保存偏好。
    pub fn get(&self, connected: bool) -> Option<&Settings> {
        if connected {
            self.bridge.as_ref()
        } else {
            self.demo.as_ref()
        }
    }

    /// 按模式写入偏好，保持另一模式不变。
    pub fn set(&mut self, connected: bool, settings: Settings) {
        if connected {
            self.bridge = Some(settings);
        } else {
            self.demo = Some(settings);
        }
    }
}

// 明确列出可落盘字段，避免保存会话、Bridge 状态或头像内容。
// 下载目录是自由文本，不再派生 Copy：每帧只克隆这一个字段。
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    #[serde(default)]
    pub lang: Language,
    pub display: Display,
    pub send_key: SendKey,
    #[serde(alias = "compact", deserialize_with = "read_layout")]
    pub reading: Reading,
    pub hide_previews: bool,
    pub hide_images: bool,
    #[serde(default)]
    pub hide_avatars: bool,
    pub hide_rail: bool,
    pub hide_badges: bool,
    #[serde(default)]
    pub count_messages: bool,
    pub alerts: Alerts,
    pub quiet_nights: bool,
    /// 只由文件夹选择器写入；空值跟随系统默认目录。
    #[serde(default)]
    pub download_dir: String,
    /// QQ 关系网渲染与布局设置；物理参数在布局时钳制到安全范围。
    pub relation_network: RelationNetworkSetting,
}

impl Settings {
    /// 把通知级别归一化到 1–5；旧文件与手工编辑都可能越界。
    pub fn normalize(&mut self) {
        self.reading.notify_level = normalize_notify_level(self.reading.notify_level);
    }

    /// 返回归一化通知级别后的副本。
    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Language {
    #[default]
    Config,
    #[serde(rename = "zh-CN")]
    Simplified,
    #[serde(rename = "zh-TW")]
    Traditional,
    #[serde(rename = "en-US")]
    English,
    #[serde(rename = "ja-JP")]
    Japanese,
    #[serde(rename = "ko-KR")]
    Korean,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
    Plain,
    Qq2008,
}

impl Density {
    pub fn text_only(self) -> bool {
        matches!(self, Self::Plain | Self::Qq2008)
    }

    pub fn compact(self) -> bool {
        self != Self::Comfortable
    }
}

/// 发送图片的压图档位：只影响本次上传的副本，已接收的图与本地原件都不动。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageQuality {
    /// 原样发送，和没有这个开关时完全一致。
    #[default]
    Original,
    /// 长边 2048、JPEG 90。
    High,
    /// 长边 1280、JPEG 82。
    Standard,
}

impl ImageQuality {
    pub fn code(self) -> u8 {
        match self {
            Self::Original => 0,
            Self::High => 1,
            Self::Standard => 2,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::High,
            2 => Self::Standard,
            _ => Self::Original,
        }
    }
}

/// 消息列表加载策略，取值沿用原版 `optimizeMethod`：
/// `infinite-loading` 分页手动加载（默认），`scroll` 滚动预加载，`none` 关闭。
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum OptimizeMethod {
    #[default]
    #[serde(rename = "infinite-loading")]
    InfiniteLoading,
    #[serde(rename = "scroll")]
    Scroll,
    #[serde(rename = "none")]
    None,
}

impl OptimizeMethod {
    pub fn from_name(name: &str) -> Self {
        match name {
            "scroll" => Self::Scroll,
            "none" => Self::None,
            _ => Self::InfiniteLoading,
        }
    }

    /// 是否保留顶部「加载更早消息」按钮的分页入口。
    pub fn manual_older(self) -> bool {
        !matches!(self, Self::None)
    }

    /// 是否在上滚接近顶部时自动补一页。
    pub fn preload_older(self) -> bool {
        matches!(self, Self::Scroll)
    }
}

/// 旧配置里的 `preload_older` 是布尔开关：true 迁到滚动预加载，false 迁到分页加载。
/// 新配置按原版三个字符串取值读入；无法识别的值退回默认分页模式。
fn read_optimize_method<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<OptimizeMethod, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum LegacyOrCurrent {
        Flag(bool),
        Name(String),
    }
    Ok(match LegacyOrCurrent::deserialize(de)? {
        LegacyOrCurrent::Flag(true) => OptimizeMethod::Scroll,
        LegacyOrCurrent::Flag(false) => OptimizeMethod::InfiniteLoading,
        LegacyOrCurrent::Name(name) => OptimizeMethod::from_name(&name),
    })
}

/// 本地贴图选择器的排序方式。默认保持原有路径顺序；旧配置的
/// `newest_stickers` 布尔开关由自定义反序列化迁移，true 表示最新添加在前。
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum StickerSort {
    #[default]
    #[serde(rename = "default")]
    Default,
    #[serde(rename = "newest")]
    Newest,
    #[serde(rename = "oldest")]
    Oldest,
}

impl StickerSort {
    pub fn from_name(name: &str) -> Self {
        match name {
            "newest" => Self::Newest,
            "oldest" => Self::Oldest,
            _ => Self::Default,
        }
    }
}

/// 旧配置里的 `newest_stickers` 是布尔开关：true 迁到最新添加在前，false 保持默认路径顺序。
fn read_sticker_sort<'de, D: serde::Deserializer<'de>>(de: D) -> Result<StickerSort, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum LegacyOrCurrent {
        Flag(bool),
        Name(String),
    }
    Ok(match LegacyOrCurrent::deserialize(de)? {
        LegacyOrCurrent::Flag(true) => StickerSort::Newest,
        LegacyOrCurrent::Flag(false) => StickerSort::Default,
        LegacyOrCurrent::Name(name) => StickerSort::from_name(&name),
    })
}

/// 表情面板的呈现布局：默认居中对话框；底部停靠为贴住窗口下缘的横向面板，
/// 对应原版「底部固定表情面板」的映射。
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum StickerPanelLayout {
    #[default]
    #[serde(rename = "dialog")]
    Dialog,
    #[serde(rename = "bottom")]
    Bottom,
}

/// 消息发送快捷键。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SendKey {
    #[default]
    Enter,
    CtrlEnter,
    ShiftEnter,
}

/// 头像形状。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AvatarShape {
    #[default]
    Circle,
    Rounded,
}

impl AvatarShape {
    /// 与头像控件的绘制圆角一致，供外层描边和叠图复用。
    pub fn radius(self, size: f32) -> f32 {
        match self {
            Self::Circle => size / 2.0,
            Self::Rounded => size * 0.22,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reading {
    pub density: Density,
    pub avatar_shape: AvatarShape,
    pub merge: bool,
    pub compact_avatars: bool,
    pub extra_gap: u8,
    pub disable_links: bool,
    pub pangu_spacing: bool,
    pub quit_on_close: bool,
    pub left_align_self: bool,
    pub hide_speaker_avatar: bool,
    pub manual_images: bool,
    pub original_images: bool,
    pub single_image: bool,
    pub disable_gestures: bool,
    /// 通知优先级 1–5，越大越先提示与排序。
    pub notify_level: u8,
    /// 分组徽标不统计 @全体；界面用正向开关取反。
    pub mute_all: bool,
    pub sort_priority: bool,
    pub clean_group_names: bool,
    /// 手动发送时在中文与英数字之间补空格。
    pub pangu_send: bool,
    /// 本地贴图排序；旧配置的 `newest_stickers` 布尔值由自定义反序列化迁移。
    #[serde(alias = "newest_stickers", deserialize_with = "read_sticker_sort")]
    pub sticker_sort: StickerSort,
    /// 表情面板布局：默认居中对话框，或停靠在窗口底部。
    pub sticker_panel: StickerPanelLayout,
    /// 历史分页/预加载策略；旧配置的 `preload_older` 布尔值由自定义反序列化迁移。
    #[serde(alias = "preload_older", deserialize_with = "read_optimize_method")]
    pub optimize_method: OptimizeMethod,
    /// 任务栏与托盘显示未读总数。
    pub show_unread_badge: bool,
    /// 发送文件时不做类型识别；界面用正向开关取反。
    pub disable_type_detection: bool,
    /// 视频附件只留占位与文件名，不提供播放入口。
    pub hide_videos: bool,
    /// 打开会话就标为已读，不必等滚动到底与窗口聚焦。
    pub select_marks_read: bool,
    /// 发送图片的压图档位，默认原样发送。
    pub image_quality: ImageQuality,
    /// 关闭超级表情：不解析也不渲染，按普通表情显示。默认开启超级表情。
    pub disable_super_face: bool,
    /// 切换会话时向 Bridge 拉取最近历史；默认保持一直自动拉取。
    pub fetch_history_on_open: bool,
    /// 登录完成后为最近一周有消息的会话自动拉取历史，默认关闭。
    pub fetch_history_on_start: bool,
    /// 静默拉取历史：不显示自动拉取的进度与结果提示，也不产生消息提醒。
    pub silent_fetch_history: bool,
    /// 点击聊天图片时交给系统默认查看器打开，不弹内置大图窗口。
    pub system_image_viewer: bool,
    /// 点击聊天视频时直接下载并交给系统默认播放器打开，不先弹视频预览。
    pub system_video_player: bool,
}

impl Reading {
    pub fn show_avatar(self) -> bool {
        !self.density.compact() || self.compact_avatars
    }

    /// 返回归一化通知级别后的副本，供界面与持久化前收口。
    pub fn normalized(self) -> Self {
        Self {
            notify_level: normalize_notify_level(self.notify_level),
            ..self
        }
    }
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            density: Density::default(),
            avatar_shape: AvatarShape::default(),
            merge: true,
            compact_avatars: false,
            extra_gap: 0,
            disable_links: false,
            pangu_spacing: false,
            quit_on_close: false,
            left_align_self: false,
            hide_speaker_avatar: false,
            manual_images: false,
            original_images: false,
            single_image: false,
            disable_gestures: false,
            notify_level: 3,
            mute_all: false,
            sort_priority: false,
            clean_group_names: false,
            pangu_send: false,
            sticker_sort: StickerSort::Default,
            sticker_panel: StickerPanelLayout::Dialog,
            optimize_method: OptimizeMethod::InfiniteLoading,
            show_unread_badge: false,
            disable_type_detection: false,
            hide_videos: false,
            select_marks_read: false,
            image_quality: ImageQuality::Original,
            disable_super_face: false,
            fetch_history_on_open: true,
            fetch_history_on_start: false,
            silent_fetch_history: false,
            system_image_viewer: false,
            system_video_player: false,
        }
    }
}

// 旧版顶层 compact 只是布尔开关。读入后统一使用新的阅读设置。
fn read_layout<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Reading, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Layout {
        Current(Reading),
        Compact(bool),
    }
    Ok(match Layout::deserialize(de)? {
        Layout::Current(settings) => settings,
        Layout::Compact(compact) => Reading {
            density: if compact {
                Density::Compact
            } else {
                Density::Comfortable
            },
            ..Reading::default()
        },
    })
}

/// 通知级别只有 1–5；旧文件或手工编辑越界时按最近的有效档位读回。
const NOTIFY_MIN: u8 = 1;
const NOTIFY_MAX: u8 = 5;

/// 把通知级别收口到合法区间。
pub fn normalize_notify_level(level: u8) -> u8 {
    level.clamp(NOTIFY_MIN, NOTIFY_MAX)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Display {
    // 沿用旧 JSON 的固定深浅布尔值，null 表示由系统决定；TOML 中省略即 None。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<bool>,
    #[serde(default)]
    pub ica_black: bool,
    #[serde(default)]
    pub ica_white: bool,
    pub zoom: Zoom,
    pub font: Font,
    pub reduce_motion: bool,
    /// 在标准配色上再拉高对比度；与深浅模式相互独立。
    #[serde(default)]
    pub high_contrast: bool,
}

impl Display {
    /// 当前明暗档位是否使用 ICA 配色。
    pub fn ica(self, dark: bool) -> bool {
        if dark { self.ica_black } else { self.ica_white }
    }
}

/// 对齐原版 Options 的八档缩放。旧文件里的 Small/Normal/Large 仍可按别名读入。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Zoom {
    #[serde(rename = "80")]
    P80,
    #[serde(rename = "90", alias = "Small")]
    P90,
    #[default]
    #[serde(rename = "100", alias = "Normal")]
    P100,
    #[serde(rename = "110", alias = "Large")]
    P110,
    #[serde(rename = "125")]
    P125,
    #[serde(rename = "150")]
    P150,
    #[serde(rename = "175")]
    P175,
    #[serde(rename = "200")]
    P200,
}

impl Zoom {
    pub const ALL: [Self; 8] = [
        Self::P80,
        Self::P90,
        Self::P100,
        Self::P110,
        Self::P125,
        Self::P150,
        Self::P175,
        Self::P200,
    ];

    pub fn percent(self) -> u16 {
        match self {
            Self::P80 => 80,
            Self::P90 => 90,
            Self::P100 => 100,
            Self::P110 => 110,
            Self::P125 => 125,
            Self::P150 => 150,
            Self::P175 => 175,
            Self::P200 => 200,
        }
    }

    pub fn factor(self) -> f32 {
        f32::from(self.percent()) / 100.0
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Font {
    #[default]
    System,
    Normal,
    Large,
    Pixels(u8),
}

impl Font {
    pub const MIN: u8 = 12;
    pub const MAX: u8 = 20;
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Alerts {
    #[default]
    Off,
    Direct,
    All,
}

/// 旧版 egui 顶层配置里有明确 CPUI 对应关系的字段映射为运行默认值。
///
/// 不改写 `cfg`；没有明确等价映射或语义可能反转的字段（例如内置图片查看器、
/// 单面板、移除群名表情、群聊消息头像等）保持默认，不在这里猜测。
pub fn settings_from_legacy(cfg: &IcaCfg) -> Settings {
    let c = &cfg.custom_chat;
    Settings {
        send_key: match c.key_to_send_message {
            MessageSendKey::Enter => SendKey::Enter,
            MessageSendKey::CtrlEnter => SendKey::CtrlEnter,
            MessageSendKey::ShiftEnter => SendKey::ShiftEnter,
        },
        hide_images: c.hide_chat_img,
        hide_rail: c.disable_chat_group || c.hide_chat_group_sidebar,
        hide_badges: c.disable_chat_group_dot,
        display: Display {
            high_contrast: c.high_contrast_chat,
            ..Display::default()
        },
        reading: Reading {
            hide_videos: c.hide_chat_video,
            disable_super_face: c.disable_super_face,
            single_image: c.disable_img_swap_in_chat,
            disable_links: c.disable_highlight_url,
            disable_gestures: c.disable_image_viewer_touch_gestures,
            pangu_spacing: c.use_pangu_to_view_msg,
            pangu_send: c.use_pangu_to_send_msg,
            select_marks_read: c.auto_read_on_select,
            // 旧布尔 true 表示按时间倒序（最新在前），false 保持默认路径顺序。
            sticker_sort: if c.sort_stickers_by_time {
                StickerSort::Newest
            } else {
                StickerSort::Default
            },
            fetch_history_on_open: cfg.ui_setting.auto_fetch_history_on_room_select,
            ..Reading::default()
        },
        relation_network: cfg.ui_setting.relation_network.clone(),
        ..Settings::default()
    }
}

/// 按原始 TOML 中显式出现的旧字段映射运行默认值；缺失字段保持 CPUI 原有默认值。
///
/// 旧版 egui 保存的配置通常包含完整 `[custom_chat]` / `[ui_setting]` 段；
/// 手写的最小配置只映射真正写出的字段，不会把 serde 默认值当成用户偏好。
pub fn settings_from_source(cfg: &IcaCfg, source: &str) -> Settings {
    let Ok(table) = toml::from_str::<toml::Table>(source) else {
        return Settings::default();
    };
    let custom = table.get("custom_chat").and_then(toml::Value::as_table);
    let ui = table.get("ui_setting").and_then(toml::Value::as_table);
    let has = |section: Option<&toml::Table>, key: &str| {
        section.is_some_and(|section| section.contains_key(key))
    };
    let mut settings = Settings::default();
    let c = &cfg.custom_chat;
    if has(custom, "key_to_send_message") {
        settings.send_key = match c.key_to_send_message {
            MessageSendKey::Enter => SendKey::Enter,
            MessageSendKey::CtrlEnter => SendKey::CtrlEnter,
            MessageSendKey::ShiftEnter => SendKey::ShiftEnter,
        };
    }
    if has(custom, "hide_chat_img") {
        settings.hide_images = c.hide_chat_img;
    }
    if has(custom, "disable_chat_group") || has(custom, "hide_chat_group_sidebar") {
        settings.hide_rail = c.disable_chat_group || c.hide_chat_group_sidebar;
    }
    if has(custom, "disable_chat_group_dot") {
        settings.hide_badges = c.disable_chat_group_dot;
    }
    if has(custom, "high_contrast_chat") {
        settings.display.high_contrast = c.high_contrast_chat;
    }
    let reading = &mut settings.reading;
    if has(custom, "hide_chat_video") {
        reading.hide_videos = c.hide_chat_video;
    }
    if has(custom, "disable_super_face") {
        reading.disable_super_face = c.disable_super_face;
    }
    if has(custom, "disable_img_swap_in_chat") {
        reading.single_image = c.disable_img_swap_in_chat;
    }
    if has(custom, "disable_highlight_url") {
        reading.disable_links = c.disable_highlight_url;
    }
    if has(custom, "disable_image_viewer_touch_gestures") {
        reading.disable_gestures = c.disable_image_viewer_touch_gestures;
    }
    if has(custom, "use_pangu_to_view_msg") {
        reading.pangu_spacing = c.use_pangu_to_view_msg;
    }
    if has(custom, "use_pangu_to_send_msg") {
        reading.pangu_send = c.use_pangu_to_send_msg;
    }
    if has(custom, "auto_read_on_select") {
        reading.select_marks_read = c.auto_read_on_select;
    }
    if has(custom, "sort_stickers_by_time") {
        reading.sticker_sort = if c.sort_stickers_by_time {
            StickerSort::Newest
        } else {
            StickerSort::Default
        };
    }
    if has(ui, "auto_fetch_history_on_room_select") {
        reading.fetch_history_on_open = cfg.ui_setting.auto_fetch_history_on_room_select;
    }
    if has(ui, "relation_network") {
        settings.relation_network = cfg.ui_setting.relation_network.clone();
    }
    settings
}

/// 旧顶层配置是否显式写入了 `[ui_setting].relation_network`；只有显式字段才视为用户值。
pub fn legacy_relation_network(cfg: &IcaCfg, source: &str) -> Option<RelationNetworkSetting> {
    let table = toml::from_str::<toml::Table>(source).ok()?;
    let ui = table.get("ui_setting")?.as_table()?;
    ui.contains_key("relation_network")
        .then(|| cfg.ui_setting.relation_network.clone())
}

/// 原始 TOML 中指定模式的 `[cpui.<mode>]` 是否显式提供了 `relation_network`。
pub fn cpui_section_has_relation_network(source: &str, connected: bool) -> bool {
    let Ok(table) = toml::from_str::<toml::Table>(source) else {
        return false;
    };
    table
        .get("cpui")
        .and_then(toml::Value::as_table)
        .and_then(|cpui| cpui.get(if connected { "bridge" } else { "demo" }))
        .and_then(toml::Value::as_table)
        .is_some_and(|section| section.contains_key("relation_network"))
}

/// 来源缺省 `relation_network` 时继承旧顶层显式配置，避免默认结构体覆盖用户自定义值。
pub fn inherit_legacy_relation_network(
    settings: &mut Settings,
    explicit: bool,
    cfg: &IcaCfg,
    source: &str,
) {
    if !explicit && let Some(legacy) = legacy_relation_network(cfg, source) {
        settings.relation_network = legacy;
    }
}

/// CPUI 保存偏好时同步更新与 `Settings` 有对应关系的旧顶层字段。
///
/// 只改写已知映射字段；其余旧字段（含未实现或无语义对应项）原样保留。
pub fn sync_legacy_fields(cfg: &mut IcaCfg, settings: &Settings) {
    let c = &mut cfg.custom_chat;
    c.key_to_send_message = match settings.send_key {
        SendKey::Enter => MessageSendKey::Enter,
        SendKey::CtrlEnter => MessageSendKey::CtrlEnter,
        SendKey::ShiftEnter => MessageSendKey::ShiftEnter,
    };
    c.hide_chat_img = settings.hide_images;
    c.hide_chat_video = settings.reading.hide_videos;
    c.disable_super_face = settings.reading.disable_super_face;
    c.disable_img_swap_in_chat = settings.reading.single_image;
    // CPUI 只有一个「显示分组栏」开关，对应旧版两项的分组显示开关。
    c.disable_chat_group = settings.hide_rail;
    c.hide_chat_group_sidebar = settings.hide_rail;
    c.disable_chat_group_dot = settings.hide_badges;
    c.disable_highlight_url = settings.reading.disable_links;
    c.sort_stickers_by_time = settings.reading.sticker_sort == StickerSort::Newest;
    c.disable_image_viewer_touch_gestures = settings.reading.disable_gestures;
    c.use_pangu_to_view_msg = settings.reading.pangu_spacing;
    c.use_pangu_to_send_msg = settings.reading.pangu_send;
    c.auto_read_on_select = settings.reading.select_marks_read;
    c.high_contrast_chat = settings.display.high_contrast;
    cfg.ui_setting.auto_fetch_history_on_room_select = settings.reading.fetch_history_on_open;
    cfg.ui_setting.relation_network = settings.relation_network.clone();
}
