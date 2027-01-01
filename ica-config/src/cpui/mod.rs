//! CPUI 偏好数据、默认值与纯逻辑方法。
//!
//! 本模块只保存纯数据类型、默认值与纯逻辑方法；依赖 CPUI 控件
//! （主题、字号快捷键、设置提交）的界面方法留在 CPUI 的扩展 trait 中。
//! `IcaCfg::cpui` 用 `[cpui.demo]` 与 `[cpui.bridge]` 两段分别保存演示/离线与
//! 连接模式的偏好；对应段缺失时使用 `Settings` 默认值，首次保存只写当前模式段。

#[cfg(test)]
mod tests;

use crate::RelationNetworkSetting;
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

/// 会话列表“清理”按钮的默认清理范围。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClearRoomsBehavior {
    Disabled,
    Hour,
    Day,
    #[default]
    Week,
    AllUnpined,
}

/// CPUI 专属配置段；每段对应一份独立的偏好快照，另存一份全局看图窗口几何。
///
/// 使用 `Option<Settings>` 区分「TOML 没有该模式段」与「已显式保存默认值」。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CpuiConfig {
    /// 离线演示 / 只读模式的偏好。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub demo: Option<Settings>,
    /// 连接 Bridge 模式的偏好。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bridge: Option<Settings>,
    /// 独立看图窗口上次的正常内容尺寸与最大化状态；不随演示/连接模式切换。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer: Option<ViewerWindow>,
}

impl CpuiConfig {
    /// 两个模式都没有保存过偏好且没有看图窗口几何时为空，不写出空的 `[cpui]` 段。
    pub fn is_empty(&self) -> bool {
        self.demo.is_none() && self.bridge.is_none() && self.viewer.is_none()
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

/// CPUI 独立看图窗口的跨重启记忆。`width`/`height` 是最后可见的非最大化内容尺寸，
/// `maximized` 单独记录；窗口重新打开时由调用方按目标显示器工作区夹取。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewerWindow {
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for ViewerWindow {
    fn default() -> Self {
        Self {
            width: 860.0,
            height: 640.0,
            maximized: false,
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
    pub reading: Reading,
    #[serde(skip_serializing_if = "ImageFilename::is_default")]
    pub image_filename: ImageFilename,
    /// 偏好草稿中的全局开关：实际存储在 `IcaCfg`，不写入模式段。
    #[serde(skip)]
    pub keep_chat_list_search_on_open: bool,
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
    /// 启动后后台检查 GitHub 发布并在有新版本时提示；默认关闭，避免离线启动等待网络。
    #[serde(default)]
    pub update_check: bool,
    /// 设为 `true` 时禁用 Ctrl+Q / Cmd+Q；仍可从托盘或窗口菜单完全退出。
    #[serde(default)]
    pub disable_quit_shortcut: bool,
}

impl Settings {
    /// 手工编辑的数值收口到生效范围。
    pub fn normalize(&mut self) {
        self.reading = self.reading.normalized();
    }

    /// 返回归一化后的副本。
    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }
}

/// 保存图片时的默认文件名；扩展名与重名处理由保存入口决定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImageFilename {
    pub timestamp: bool,
    pub format: String,
}

impl ImageFilename {
    pub const DEFAULT_FORMAT: &str = "%Y%m%d-%H%M%S";

    fn is_default(&self) -> bool {
        self.timestamp && self.format == Self::DEFAULT_FORMAT
    }
}

impl Default for ImageFilename {
    fn default() -> Self {
        Self {
            timestamp: true,
            format: Self::DEFAULT_FORMAT.to_owned(),
        }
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
    /// 是否为纯文字布局（`Plain`、`Qq2008`）；`Compact` 不在此列。
    pub fn text_only(self) -> bool {
        matches!(self, Self::Plain | Self::Qq2008)
    }

    /// 是否为非宽松布局：除 `Comfortable` 外的三档都为真。
    pub fn compact(self) -> bool {
        self != Self::Comfortable
    }
}

/// 左侧会话列表只有两种行高，与聊天气泡或纯文本布局独立。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoomListDensity {
    #[default]
    Comfortable,
    Compact,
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
    /// 本地偏好原子快照使用的数字编码：原图 0、高清 1、标准 2；供无锁读取当前压图档位，
    /// 不是 Bridge 协议字段，也不参与 TOML 序列化。
    pub fn code(self) -> u8 {
        match self {
            Self::Original => 0,
            Self::High => 1,
            Self::Standard => 2,
        }
    }

    /// 把本地偏好快照的数字编码还原；未知值保守退回不压图、不改原件的 `Original`。
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::High,
            2 => Self::Standard,
            _ => Self::Original,
        }
    }
}

/// 消息列表加载策略：默认 `scroll` 向上继续滚动接近顶部时自动加载更早消息，`none` 关闭。
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum OptimizeMethod {
    #[default]
    #[serde(rename = "scroll")]
    Scroll,
    #[serde(rename = "none")]
    None,
}

impl OptimizeMethod {
    /// 是否在上滚接近顶部时自动补一页。
    pub fn preload_older(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// 本地贴图选择器的排序方式。默认保持原有路径顺序。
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
    /// 未保存过列表密度时，按旧版本的消息密度恢复原有列表观感。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_list_density: Option<RoomListDensity>,
    pub avatar_shape: AvatarShape,
    pub merge: bool,
    pub compact_avatars: bool,
    pub extra_gap: u8,
    pub disable_links: bool,
    pub pangu_spacing: bool,
    /// Windows 偏好页显示的是反向选项「关闭主窗口后驻留系统托盘」。
    /// 设为 `false` 只允许驻留；连接页、离线演示或托盘不可用时仍会退出。
    pub quit_on_close: bool,
    /// 同账号切换会话时携带普通草稿；关闭后按会话独立保存，仍会落盘。
    pub carry_draft: bool,
    pub left_align_self: bool,
    pub hide_speaker_avatar: bool,
    pub manual_images: bool,
    /// 每次打开 @ 成员浮层时的初始顺序；浮层里的临时切换不保存。
    #[serde(skip_serializing_if = "is_true")]
    pub mention_admins_first: bool,
    pub original_images: bool,
    /// 普通聊天单张图片的编码文件下载上限，不改变解码内存预算。
    #[serde(skip_serializing_if = "is_default_chat_image_limit")]
    pub chat_image_limit_mib: i64,
    /// 聊天图片磁盘缓存的闲置保留天数。
    #[serde(skip_serializing_if = "is_default_chat_image_cache_days")]
    pub chat_image_cache_days: i64,
    /// 普通聊天原图进入独立的大图磁盘缓存；默认不自动落盘。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub archive_large_chat_images: bool,
    /// 允许同时打开多个内置图片查看窗；关闭后点击新图会复用已有窗口。
    #[serde(skip_serializing_if = "is_true")]
    pub allow_multiple_image_windows: bool,
    pub single_image: bool,
    /// 到达首尾后是否继续从另一端翻页，默认关闭。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub loop_images: bool,
    pub disable_gestures: bool,
    /// 通知优先级 1–5，越大越先提示与排序。
    pub notify_level: u8,
    /// 分组徽标不统计 @全体；界面用正向开关取反。
    pub mute_all: bool,
    pub sort_priority: bool,
    pub clean_group_names: bool,
    /// 手动发送时在中文与英数字之间补空格。
    pub pangu_send: bool,
    /// 本地贴图排序。
    pub sticker_sort: StickerSort,
    /// 仅自动同步当前已确认的 Bridge 账号图库；默认关闭。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_sticker_sync: bool,
    /// 表情面板布局：默认居中对话框，或停靠在窗口底部。
    pub sticker_panel: StickerPanelLayout,
    /// 历史分页/预加载策略。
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
    /// 会话列表“清理”按钮的默认行为；旧配置缺失时沿用一周。
    pub clear_rooms_behavior: ClearRoomsBehavior,
    /// 点击聊天图片时交给系统默认查看器打开，不弹内置大图窗口。
    pub system_image_viewer: bool,
    /// 点击聊天视频时直接下载并交给系统默认播放器打开，不先弹视频预览。
    pub system_video_player: bool,
    /// 普通聊天图片自动与手动加载共用的并发上限（1–20，默认 5）。
    #[serde(skip_serializing_if = "is_default_chat_image_concurrency")]
    pub chat_image_concurrency: i64,
    /// 普通聊天文件的分片上传上限（64–4096 MiB，默认 4096）。
    /// 不适用于以图片形式发送的附件、群文件管理或闪传。
    #[serde(skip_serializing_if = "is_default_chat_file_upload_limit")]
    pub chat_file_upload_limit_mib: i64,
    /// 是否把当前 Bridge 账号的已确认事件镜像到本地 SQLite 历史库。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub local_database_mirror: bool,
}

impl Reading {
    /// 单张普通聊天图片下载上限的 MiB 档位（8–1024，含端点）；读回旧值或手填值统一钳制到该闭区间。
    /// 此上限只用于普通聊天图片；外链图片、表情和 GIF 沿用各自原限制，内置预览另有限制。
    pub const CHAT_IMAGE_LIMIT_MIB: std::ops::RangeInclusive<i64> = 8..=1024;
    const DEFAULT_CHAT_IMAGE_LIMIT_MIB: i64 = 32;
    pub const CHAT_IMAGE_CACHE_DAYS: std::ops::RangeInclusive<i64> = 1..=30;
    pub const DEFAULT_CHAT_IMAGE_CACHE_DAYS: i64 = 7;
    pub const CHAT_IMAGE_CONCURRENCY: std::ops::RangeInclusive<i64> = 1..=20;
    pub const DEFAULT_CHAT_IMAGE_CONCURRENCY: i64 = 5;
    pub const CHAT_FILE_UPLOAD_LIMIT_MIB: std::ops::RangeInclusive<i64> = 64..=4096;
    pub const DEFAULT_CHAT_FILE_UPLOAD_LIMIT_MIB: i64 = 4096;

    fn normalized_chat_image_limit_mib(self) -> i64 {
        self.chat_image_limit_mib.clamp(
            *Self::CHAT_IMAGE_LIMIT_MIB.start(),
            *Self::CHAT_IMAGE_LIMIT_MIB.end(),
        )
    }

    /// 始终钳制手填配置，包括未经过偏好界面的调用点。
    pub fn chat_image_limit_bytes(self) -> u64 {
        self.normalized_chat_image_limit_mib().unsigned_abs() * 1024 * 1024
    }

    /// 返回普通聊天附件的分片上传字节上限，手工配置也会钳制到安全范围。
    pub fn chat_file_upload_limit_bytes(self) -> u64 {
        self.chat_file_upload_limit_mib
            .clamp(
                *Self::CHAT_FILE_UPLOAD_LIMIT_MIB.start(),
                *Self::CHAT_FILE_UPLOAD_LIMIT_MIB.end(),
            )
            .unsigned_abs()
            * 1024
            * 1024
    }

    /// 宽松布局（`Comfortable`）始终为头像留出显示位置；其它三档默认不显示，只有打开 `compact_avatars`
    /// 才启用紧凑布局的小头像。
    pub fn show_avatar(self) -> bool {
        !self.density.compact() || self.compact_avatars
    }

    pub fn room_list_density(self) -> RoomListDensity {
        self.room_list_density.unwrap_or(if self.density.compact() {
            RoomListDensity::Compact
        } else {
            RoomListDensity::Comfortable
        })
    }

    /// 返回数值归一化后的副本，供界面与持久化前收口。
    pub fn normalized(self) -> Self {
        Self {
            notify_level: normalize_notify_level(self.notify_level),
            chat_image_limit_mib: self.normalized_chat_image_limit_mib(),
            chat_image_cache_days: self.chat_image_cache_days.clamp(
                *Self::CHAT_IMAGE_CACHE_DAYS.start(),
                *Self::CHAT_IMAGE_CACHE_DAYS.end(),
            ),
            chat_image_concurrency: self.chat_image_concurrency.clamp(
                *Self::CHAT_IMAGE_CONCURRENCY.start(),
                *Self::CHAT_IMAGE_CONCURRENCY.end(),
            ),
            chat_file_upload_limit_mib: self.chat_file_upload_limit_mib.clamp(
                *Self::CHAT_FILE_UPLOAD_LIMIT_MIB.start(),
                *Self::CHAT_FILE_UPLOAD_LIMIT_MIB.end(),
            ),
            ..self
        }
    }
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            density: Density::default(),
            room_list_density: None,
            avatar_shape: AvatarShape::default(),
            merge: true,
            compact_avatars: false,
            extra_gap: 0,
            disable_links: false,
            pangu_spacing: false,
            quit_on_close: false,
            carry_draft: true,
            left_align_self: false,
            hide_speaker_avatar: false,
            manual_images: false,
            mention_admins_first: true,
            original_images: false,
            chat_image_limit_mib: Self::DEFAULT_CHAT_IMAGE_LIMIT_MIB,
            chat_image_cache_days: Self::DEFAULT_CHAT_IMAGE_CACHE_DAYS,
            archive_large_chat_images: false,
            allow_multiple_image_windows: true,
            single_image: false,
            loop_images: false,
            disable_gestures: false,
            notify_level: 3,
            mute_all: false,
            sort_priority: false,
            clean_group_names: false,
            pangu_send: false,
            sticker_sort: StickerSort::Default,
            auto_sticker_sync: false,
            sticker_panel: StickerPanelLayout::Dialog,
            optimize_method: OptimizeMethod::Scroll,
            show_unread_badge: false,
            disable_type_detection: false,
            hide_videos: false,
            select_marks_read: false,
            image_quality: ImageQuality::Original,
            disable_super_face: false,
            fetch_history_on_open: true,
            fetch_history_on_start: false,
            silent_fetch_history: false,
            clear_rooms_behavior: ClearRoomsBehavior::default(),
            system_image_viewer: false,
            system_video_player: false,
            chat_image_concurrency: Self::DEFAULT_CHAT_IMAGE_CONCURRENCY,
            chat_file_upload_limit_mib: Self::DEFAULT_CHAT_FILE_UPLOAD_LIMIT_MIB,
            local_database_mirror: false,
        }
    }
}

// 默认值不写入文件，便于未更改该设置的用户继续用旧版。
fn is_default_chat_image_limit(value: &i64) -> bool {
    *value == Reading::DEFAULT_CHAT_IMAGE_LIMIT_MIB
}

fn is_default_chat_image_cache_days(value: &i64) -> bool {
    *value == Reading::DEFAULT_CHAT_IMAGE_CACHE_DAYS
}

fn is_default_chat_image_concurrency(value: &i64) -> bool {
    *value == Reading::DEFAULT_CHAT_IMAGE_CONCURRENCY
}

fn is_default_chat_file_upload_limit(value: &i64) -> bool {
    *value == Reading::DEFAULT_CHAT_FILE_UPLOAD_LIMIT_MIB
}

fn is_true(value: &bool) -> bool {
    *value
}

/// 通知级别只有 1–5；旧文件或手工编辑越界时按最近的有效档位读回。
const NOTIFY_MIN: u8 = 1;
const NOTIFY_MAX: u8 = 5;

/// 把通知级别收口到合法区间。
pub fn normalize_notify_level(level: u8) -> u8 {
    level.clamp(NOTIFY_MIN, NOTIFY_MAX)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePalette {
    #[default]
    Default,
    Ica,
    WincDay,
    WincPaper,
    WincNight,
    WincSlate,
    PitchBlack,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Display {
    // 固定深浅布尔值，null 表示由系统决定；TOML 中省略即 None。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<bool>,
    /// Winc 官方色系的浅色选择；Default 保持原有标准/ICA 布尔配置兼容。
    #[serde(default)]
    pub light_palette: ThemePalette,
    /// Winc 官方色系的深色选择；Default 保持原有标准/ICA 布尔配置兼容。
    #[serde(default)]
    pub dark_palette: ThemePalette,
    pub zoom: Zoom,
    pub font: Font,
    #[serde(skip_serializing_if = "FontAntialias::is_system")]
    pub font_antialias: FontAntialias,
    #[serde(skip_serializing_if = "RoomTitleWeight::is_default")]
    pub room_title_weight: RoomTitleWeight,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_time_size: Option<u8>,
    pub reduce_motion: bool,
    /// 在标准配色上再拉高对比度；与深浅模式相互独立。
    #[serde(default)]
    pub high_contrast: bool,
}

impl Display {
    pub fn palette(self, dark: bool) -> ThemePalette {
        if dark {
            self.dark_palette
        } else {
            self.light_palette
        }
    }

    pub const ROOM_TIME_MIN: u8 = 10;
    pub const ROOM_TIME_MAX: u8 = 14;

    pub fn room_time_size(self) -> u8 {
        self.room_time_size
            .unwrap_or(11)
            .clamp(Self::ROOM_TIME_MIN, Self::ROOM_TIME_MAX)
    }
}

/// 把旧 `[cpui.*.display]` 中的 `ica_black`/`ica_white` 一次性迁移为主题枚举。
/// 返回迁移后的 TOML 与是否发生变化；未命中旧字段时原样返回，避免无意义重排配置。
pub fn migrate_theme_source(source: &str) -> anyhow::Result<(String, bool)> {
    let mut root: Table = toml::from_str(source)?;
    let mut changed = false;
    if let Some(cpui) = root.get_mut("cpui").and_then(Value::as_table_mut) {
        for mode in ["demo", "bridge"] {
            let Some(display) = cpui
                .get_mut(mode)
                .and_then(Value::as_table_mut)
                .and_then(|settings| settings.get_mut("display"))
                .and_then(Value::as_table_mut)
            else {
                continue;
            };
            let old_dark = display
                .remove("ica_black")
                .and_then(|value| value.as_bool());
            let old_light = display
                .remove("ica_white")
                .and_then(|value| value.as_bool());
            if let Some(true) = old_dark {
                display
                    .entry("dark_palette")
                    .or_insert_with(|| Value::String("ica".into()));
                changed = true;
            } else if old_dark.is_some() {
                changed = true;
            }
            if let Some(true) = old_light {
                display
                    .entry("light_palette")
                    .or_insert_with(|| Value::String("ica".into()));
                changed = true;
            } else if old_light.is_some() {
                changed = true;
            }
        }
    }
    if changed {
        Ok((toml::to_string(&root)?, true))
    } else {
        Ok((source.to_owned(), false))
    }
}

/// 应用内文字抗锯齿；默认保留 CPUI 的系统行为。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontAntialias {
    #[default]
    System,
    Grayscale,
    Rgb,
    Bgr,
    VerticalRgb,
    VerticalBgr,
}

impl FontAntialias {
    fn is_system(&self) -> bool {
        *self == Self::System
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomTitleWeight {
    Regular,
    Semibold,
    #[default]
    Bold,
}

impl RoomTitleWeight {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// 对齐原版 Options 的八档缩放，按百分比字符串保存。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Zoom {
    #[serde(rename = "80")]
    P80,
    #[serde(rename = "90")]
    P90,
    #[default]
    #[serde(rename = "100")]
    P100,
    #[serde(rename = "110")]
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
