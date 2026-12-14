//! 账号配置只读。全局偏好按演示 / 连接模式独立保存；只有外观支持临时预览。

mod dialog;
mod storage;
#[cfg(test)]
#[path = "tests/preferences.rs"]
mod tests;

use chrono::{Local, Timelike};
use cpui::{Appearance, Attention, IconName, Locale, Shortcut, TextScale, Theme, Ui, Window};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

use crate::{
    composer::SendKey,
    model::{Chat, Room},
    shell,
};
pub use dialog::{show, show_window, window};
pub use storage::load;

const DIALOG: &str = "preferences";

pub struct Preferences {
    pub hide_previews: bool,
    pub hide_images: bool,
    pub hide_avatars: bool,
    pub reading: Reading,
    pub download_dir: String,
    lang: Language,
    apply_language: bool,
    pub display: Display,
    alerts: Alerts,
    quiet_nights: bool,
    pending: usize,
    store: storage::Store,
    editor: Option<dialog::Editor>,
    apply_display: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            hide_previews: false,
            hide_images: false,
            hide_avatars: false,
            reading: Reading::default(),
            download_dir: String::new(),
            lang: Language::Config,
            apply_language: true,
            display: Display::default(),
            alerts: Alerts::default(),
            quiet_nights: false,
            pending: 0,
            store: storage::Store::default(),
            editor: None,
            apply_display: false,
        }
    }
}

// 明确列出可落盘字段，避免保存会话、Bridge 状态或头像内容。
// 下载目录是自由文本，不再派生 Copy：每帧只克隆这一个字段。
#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    lang: Language,
    display: Display,
    send_key: SendKey,
    #[serde(alias = "compact", deserialize_with = "read_layout")]
    reading: Reading,
    hide_previews: bool,
    hide_images: bool,
    #[serde(default)]
    hide_avatars: bool,
    hide_rail: bool,
    hide_badges: bool,
    #[serde(default)]
    count_messages: bool,
    alerts: Alerts,
    quiet_nights: bool,
    /// 只由文件夹选择器写入；空值跟随系统默认目录。
    #[serde(default)]
    download_dir: String,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Language {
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

impl Language {
    fn locale(self, chat: &Chat) -> Locale {
        match self {
            Self::Config => chat
                .bridge
                .as_ref()
                .and_then(|bridge| bridge.lang.as_deref())
                .and_then(|tag| Locale::for_language(tag.trim()))
                .unwrap_or_else(Locale::zh_cn),
            Self::Simplified => Locale::zh_cn(),
            Self::Traditional => Locale::zh_tw(),
            Self::English => Locale::en(),
            Self::Japanese => Locale::ja(),
            Self::Korean => Locale::ko(),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
    fn code(self) -> u8 {
        match self {
            Self::Original => 0,
            Self::High => 1,
            Self::Standard => 2,
        }
    }

    fn from_code(code: u8) -> Self {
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

/// 发送侧在 GUI 之外构造命令，拿不到 Chat；用这个镜像跟随已保存的档位。
static IMAGE_QUALITY: AtomicU8 = AtomicU8::new(0);

pub fn image_quality() -> ImageQuality {
    ImageQuality::from_code(IMAGE_QUALITY.load(Ordering::Relaxed))
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reading {
    pub density: Density,
    pub avatar_shape: shell::AvatarShape,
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
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            density: Density::default(),
            avatar_shape: shell::AvatarShape::default(),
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

impl Preferences {
    pub fn colors(&self, theme: Theme) -> shell::ChatColors {
        let display = self
            .editor
            .as_ref()
            .map_or(self.display, |e| e.draft.display);
        shell::ChatColors::new(theme, display.ica(theme.is_dark()))
    }

    pub fn reading(&self) -> Reading {
        self.editor
            .as_ref()
            .map_or(self.reading, |e| e.draft.reading)
    }

    /// 已保存的阅读设置：预览草稿只影响显示，不能决定发送或落盘行为。
    pub fn committed_reading(&self) -> Reading {
        self.reading
    }

    /// 独立窗口被标题栏关闭：放弃草稿，下一帧恢复已保存的外观。
    pub fn discard(&mut self) {
        self.editor = None;
        self.apply_display = true;
    }
}

pub fn toggle_theme(ui: &mut Ui<'_>, chat: &mut Chat) {
    let dark = !ui.theme().is_dark();
    chat.preferences.display.dark = Some(dark);
    ui.set_appearance(if dark {
        Appearance::Dark
    } else {
        Appearance::Light
    });
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Display {
    // 沿用旧 JSON 的固定深浅布尔值，null 表示由系统决定。
    dark: Option<bool>,
    #[serde(default)]
    ica_black: bool,
    #[serde(default)]
    ica_white: bool,
    zoom: Zoom,
    font: Font,
    reduce_motion: bool,
    /// 在标准配色上再拉高对比度；与深浅模式相互独立。
    #[serde(default)]
    high_contrast: bool,
}

/// 对齐原版 Options 的八档缩放。旧文件里的 Small/Normal/Large 仍可按别名读入。
#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Font {
    #[default]
    System,
    Normal,
    Large,
    Pixels(u8),
}

impl Font {
    const MIN: u8 = 12;
    const MAX: u8 = 20;

    fn pixels(ui: &Ui<'_>) -> u8 {
        (ui.theme().font_size.round() as u8).clamp(Self::MIN, Self::MAX)
    }

    fn shortcut(ui: &Ui<'_>) -> Option<Self> {
        let pressed = |key| ui.shortcut_pressed(Shortcut::command(key));
        let plus = ['+', '=']
            .into_iter()
            .any(|key| pressed(key) || ui.shortcut_pressed(Shortcut::command(key).shift()));
        if pressed('0') {
            Some(Self::System)
        } else if plus {
            Some(Self::Pixels((Self::pixels(ui) + 1).min(Self::MAX)))
        } else if pressed('-') {
            Some(Self::Pixels((Self::pixels(ui) - 1).max(Self::MIN)))
        } else {
            None
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Alerts {
    #[default]
    Off,
    Direct,
    All,
}

impl Display {
    fn ica(self, dark: bool) -> bool {
        if dark { self.ica_black } else { self.ica_white }
    }

    /// 高对比度优先于 ICA 配色：它只改对比，不改深浅。
    pub fn theme(self, dark: bool) -> Theme {
        let mut theme = if self.high_contrast {
            shell::high_contrast_theme(dark)
        } else if self.ica(dark) {
            shell::ica_theme(dark)
        } else {
            shell::theme(dark)
        };
        if self.reduce_motion {
            theme.motion = 0.0;
        }
        theme
    }

    /// 启动时注册给宿主的两套主题；高对比度也走这里，首帧就不会闪回标准配色。
    pub fn themes(self) -> (Theme, Theme) {
        (self.theme(false), self.theme(true))
    }

    fn apply(self, ui: &mut Ui<'_>) {
        let theme = |dark| self.theme(dark);
        ui.set_themes(theme(false), theme(true));
        ui.set_appearance(match self.dark {
            None => Appearance::System,
            Some(true) => Appearance::Dark,
            Some(false) => Appearance::Light,
        });
        ui.set_text_scale(match self.font {
            Font::System => TextScale::System,
            Font::Normal => TextScale::Fixed(1.0),
            Font::Large => TextScale::Fixed(1.15),
            Font::Pixels(px) => {
                TextScale::Fixed(f32::from(px.clamp(Font::MIN, Font::MAX)) / theme(false).font_size)
            }
        });
        ui.set_zoom(self.zoom.factor());
    }
}

/// 通知级别只有 1–5；旧文件或手工编辑越界时按最近的有效档位读回。
const NOTIFY_MIN: u8 = 1;
const NOTIFY_MAX: u8 = 5;

fn normalize_notify_level(level: u8) -> u8 {
    level.clamp(NOTIFY_MIN, NOTIFY_MAX)
}

impl Settings {
    fn current(chat: &Chat) -> Self {
        let p = &chat.preferences;
        Self {
            lang: p.lang,
            display: p.display,
            send_key: chat.send_key,
            reading: Reading {
                notify_level: normalize_notify_level(p.reading.notify_level),
                ..p.reading
            },
            hide_previews: p.hide_previews,
            hide_images: p.hide_images,
            hide_avatars: p.hide_avatars,
            hide_rail: chat.groups.disable_chat_group || chat.groups.hide_chat_group_sidebar,
            hide_badges: chat.groups.disable_chat_group_dot,
            count_messages: chat.groups.count_messages,
            alerts: p.alerts,
            quiet_nights: p.quiet_nights,
            download_dir: p.download_dir.clone(),
        }
    }

    fn apply(&self, chat: &mut Chat) {
        let p = &mut chat.preferences;
        p.apply_language |= p.lang != self.lang;
        p.lang = self.lang;
        p.display = self.display;
        chat.send_key = self.send_key;
        p.reading = Reading {
            notify_level: normalize_notify_level(self.reading.notify_level),
            ..self.reading
        };
        p.hide_previews = self.hide_previews;
        p.hide_images = self.hide_images;
        p.hide_avatars = self.hide_avatars;
        if let Some(bridge) = &mut chat.bridge {
            bridge.avatars.set_enabled(!self.hide_avatars);
            bridge.fetch_history_on_open = self.reading.fetch_history_on_open;
        }
        if !self.hide_rail {
            chat.groups.disable_chat_group = false;
        }
        chat.groups.hide_chat_group_sidebar = self.hide_rail;
        chat.groups.disable_chat_group_dot = self.hide_badges;
        chat.groups.count_messages = self.count_messages;
        p.alerts = self.alerts;
        p.quiet_nights = self.quiet_nights;
        p.download_dir = self.download_dir.clone();
        // 发送侧只认已保存的档位：草稿预览不会影响下一次发送。
        IMAGE_QUALITY.store(self.reading.image_quality.code(), Ordering::Relaxed);
    }

    /// 通知与分组计数共用 Reading 上的通知级别：普通会话必须达到门槛。
    /// Off/Direct/All、夜间与显式免打扰保持原语义，@ 不穿透免打扰。
    /// 会话级通知模式与列表/群助手同一套谓词：屏蔽（3）永不提醒；仅提及（2）只在
    /// 「全部」范围下认 @我 与未被静音统计的 @全体，普通消息不按普通未读弹提醒。
    fn allows_alert(&self, room: &Room, hour: u32) -> bool {
        use crate::shell::assistant;
        if assistant::blocked(room) || (self.quiet_nights && !(8..22).contains(&hour)) {
            return false;
        }
        // 仅提及的群在 Bridge 里按优先级 1 落库，muted 必为真；先按通知模式判定，
        // 「全部」范围下只认 @我 或未被静音统计的 @全体，不能被派生的免打扰标记提前挡掉。
        if assistant::is_assistant(room) {
            return matches!(self.alerts, Alerts::All)
                && (room.at_me || (room.at_all && !self.reading.mute_all));
        }
        if room.muted {
            return false;
        }
        let reached = room.priority >= self.reading.notify_level;
        match self.alerts {
            Alerts::Off => false,
            Alerts::Direct => !room.group && reached,
            Alerts::All => reached,
        }
    }
}

/// 实时来信与系统通知共用同一道提醒门槛。
pub fn alerts(chat: &Chat, index: usize, hour: u32) -> bool {
    chat.rooms
        .get(index)
        .is_some_and(|room| Settings::current(chat).allows_alert(room, hour))
}

/// 仅实时来信触发，不从历史加载、未读计数或窗口重绘推断。
pub fn incoming(chat: &mut Chat, index: usize) {
    if alerts(chat, index, Local::now().hour()) {
        chat.preferences.pending = chat.preferences.pending.saturating_add(1);
    }
}

/// 主窗、独立聊天窗与图片查看器共享 CPUI 外观；侧栏与输入栏快捷修改也要保存。
pub fn sync(ui: &mut Ui<'_>, chat: &mut Chat) {
    if std::mem::take(&mut chat.preferences.apply_language) {
        ui.set_locale(chat.preferences.lang.locale(chat));
    }
    if ui.window() != crate::viewer::window()
        && let Some(font) = Font::shortcut(ui)
    {
        let p = &mut chat.preferences;
        let display = match &mut p.editor {
            Some(editor) => &mut editor.draft.display,
            None => &mut p.display,
        };
        display.font = font;
        display.apply(ui);
    }
    let current = Settings::current(chat);
    let p = &mut chat.preferences;
    if std::mem::take(&mut p.apply_display) {
        current.display.apply(ui);
    }
    p.store.sync(ui, current);
    if ui.window() == Window::MAIN {
        let count = std::mem::take(&mut p.pending);
        if count > 0 {
            if ui.window_focused() {
                ui.toast(crate::i18n::text(ui).message_count(count));
            } else {
                ui.request_attention(Attention::Informational);
            }
        }
    }
}

pub fn button(ui: &mut Ui<'_>) {
    let tr = crate::i18n::text(ui);
    if ui
        .button(tr.preferences_title)
        .ghost()
        .icon(IconName::Settings)
        .icon_only()
        .tooltip(tr.preferences_button_tooltip)
        .clicked()
    {
        dialog::open(ui);
    }
}
