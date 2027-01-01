//! 连接凭据只读。全局偏好按演示 / 连接模式独立保存；Noticer 授权只在连接模式下编辑。
//!
//! 纯偏好数据类型与 serde 兼容规则位于 `ica_config::cpui`；这里通过扩展 trait
//! 提供依赖 Chat / CPUI 控件的运行逻辑，并 re-export 保持原有调用路径兼容。

pub mod cache_overview;
pub mod config_editor;
mod dialog;
mod image_filename;
mod storage;
#[cfg(test)]
mod tests;

use chrono::{Local, Timelike};
use cpui::{
    Appearance, Attention, FontWeight, IconName, Locale, Shortcut, SubpixelOrder, TextAntialias,
    TextScale, Theme, Ui, Window,
};
use std::sync::atomic::{AtomicU8, Ordering};

use crate::{
    chat::shell,
    model::{Chat, Room},
};
pub use dialog::{open, open_about, open_noticer, show, show_window, window};
pub use ica_config::RelationNetworkSetting;
use ica_config::cpui::ImageFilename;
pub use ica_config::cpui::{
    Alerts, ClearRoomsBehavior, Density, Display, Font, FontAntialias, ImageQuality, Language,
    OptimizeMethod, Reading, RoomListDensity, RoomTitleWeight, SendKey, Settings,
    StickerPanelLayout, StickerSort, ThemePalette, Zoom,
};
pub use image_filename::image_filename_stem;
pub use storage::{load, load_connected};

const DIALOG: &str = "preferences";

pub struct Preferences {
    pub hide_previews: bool,
    pub hide_images: bool,
    pub hide_avatars: bool,
    pub reading: Reading,
    pub image_filename: ImageFilename,
    pub keep_chat_list_search_on_open: bool,
    /// QQ 关系网渲染与布局设置，关系网打开时读取。
    pub relation_network: RelationNetworkSetting,
    pub download_dir: String,
    lang: Language,
    apply_language: bool,
    pub display: Display,
    alerts: Alerts,
    quiet_nights: bool,
    /// 是否在启动后后台检查更新。
    pub update_check: bool,
    /// 是否禁用 Ctrl+Q / Cmd+Q 完全退出快捷键。
    pub disable_quit_shortcut: bool,
    pending: usize,
    store: storage::Store,
    editor: Option<dialog::Editor>,
    pub cache_overview: cache_overview::Panel,
    pub updater: crate::app::updater::Panel,
    apply_display: bool,
    /// 配置顶层 `lang`，演示模式没有 Bridge 时也沿用 follow-config 语言来源。
    pub config_lang: Option<String>,
    /// 配置中显式写出的初始窗口几何；缺失字段为 CPUI 默认尺寸。
    pub window_geometry: crate::bridge::config::WindowGeometry,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            hide_previews: false,
            hide_images: false,
            hide_avatars: false,
            reading: Reading::default(),
            image_filename: ImageFilename::default(),
            keep_chat_list_search_on_open: false,
            relation_network: RelationNetworkSetting::default(),
            download_dir: String::new(),
            lang: Language::Config,
            apply_language: true,
            display: Display::default(),
            alerts: Alerts::default(),
            quiet_nights: false,
            update_check: false,
            disable_quit_shortcut: false,
            pending: 0,
            store: storage::Store::default(),
            editor: None,
            cache_overview: cache_overview::Panel::default(),
            updater: crate::app::updater::Panel::default(),
            apply_display: false,
            config_lang: None,
            window_geometry: crate::bridge::config::WindowGeometry::default(),
        }
    }
}

/// 依赖 CPUI 主题与控件的显示偏好操作。
///
/// 纯类型已迁入 `ica_config::cpui`，跨 crate 不能写固有 impl，因此由 CPUI
/// 通过该 trait 提供主题派生与应用，调用点需把 trait 引入作用域。
pub trait DisplayUi {
    fn theme(self, dark: bool) -> Theme;
    /// 启动时注册给宿主的两套主题；高对比度也走这里，首帧就不会闪回标准配色。
    fn themes(self) -> (Theme, Theme);
    fn apply(self, ui: &mut Ui<'_>);
}

impl DisplayUi for Display {
    /// 高对比度优先于 ICA 配色：它只改对比，不改深浅。
    fn theme(self, dark: bool) -> Theme {
        let mut theme = if self.high_contrast {
            shell::high_contrast_theme(dark)
        } else {
            match self.palette(dark) {
                ThemePalette::Default => shell::theme(dark),
                ThemePalette::Ica => shell::ica_theme(dark),
                ThemePalette::WincDay => shell::winc_day_theme(),
                ThemePalette::WincPaper => shell::winc_paper_theme(),
                ThemePalette::WincNight => shell::winc_night_theme(),
                ThemePalette::WincSlate => shell::winc_slate_theme(),
                ThemePalette::PitchBlack => shell::pitch_black_theme(),
            }
        };
        if self.reduce_motion {
            theme.motion = 0.0;
        }
        theme
    }

    fn themes(self) -> (Theme, Theme) {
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

/// 依赖当前控件字号与快捷键的字号档位操作。
pub trait FontUi {
    fn pixels(ui: &Ui<'_>) -> u8;
    fn shortcut(ui: &Ui<'_>) -> Option<Self>
    where
        Self: Sized;
}

impl FontUi for Font {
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

pub fn title_weight(weight: RoomTitleWeight) -> FontWeight {
    match weight {
        RoomTitleWeight::Regular => FontWeight::NORMAL,
        RoomTitleWeight::Semibold => FontWeight::SEMIBOLD,
        RoomTitleWeight::Bold => FontWeight::BOLD,
    }
}

/// CPUI 只传播主题、字号等窗口样式，不传播抗锯齿。每个窗口在绘制时取同一份草稿；
/// 临时 A/B 比较只覆盖显示偏好页的窗口，其他窗口继续实时显示草稿。
pub fn sync_font_rendering(ui: &mut Ui<'_>, chat: &Chat) {
    let choice = chat
        .preferences
        .editor
        .as_ref()
        .map_or(chat.preferences.display.font_antialias, |editor| {
            editor.font_antialias(ui.window(), chat.preferences.display)
        });
    ui.set_text_antialias(match choice {
        FontAntialias::System => TextAntialias::System,
        FontAntialias::Grayscale => TextAntialias::Grayscale,
        FontAntialias::Rgb => TextAntialias::Subpixel(SubpixelOrder::Rgb),
        FontAntialias::Bgr => TextAntialias::Subpixel(SubpixelOrder::Bgr),
        FontAntialias::VerticalRgb => TextAntialias::Subpixel(SubpixelOrder::VerticalRgb),
        FontAntialias::VerticalBgr => TextAntialias::Subpixel(SubpixelOrder::VerticalBgr),
    });
}

/// 发送侧在 GUI 之外构造命令，拿不到 Chat；用这个镜像跟随已保存的档位。
static IMAGE_QUALITY: AtomicU8 = AtomicU8::new(0);

pub fn image_quality() -> ImageQuality {
    ImageQuality::from_code(IMAGE_QUALITY.load(Ordering::Relaxed))
}

/// 依赖 Chat / 分组运行态与提醒规则的设置操作。
pub trait SettingsExt {
    fn current(chat: &Chat) -> Self;
    fn apply(&self, chat: &mut Chat);
    fn allows_alert(&self, room: &Room, hour: u32) -> bool;
}

impl SettingsExt for Settings {
    fn current(chat: &Chat) -> Self {
        let p = &chat.preferences;
        Self {
            lang: p.lang,
            display: p.display,
            send_key: chat.send_key,
            reading: p.reading.normalized(),
            image_filename: p.image_filename.clone(),
            keep_chat_list_search_on_open: p.keep_chat_list_search_on_open,
            hide_previews: p.hide_previews,
            hide_images: p.hide_images,
            hide_avatars: p.hide_avatars,
            hide_rail: chat.groups.disable_chat_group || chat.groups.hide_chat_group_sidebar,
            hide_badges: chat.groups.disable_chat_group_dot,
            count_messages: chat.groups.count_messages,
            alerts: p.alerts,
            quiet_nights: p.quiet_nights,
            download_dir: p.download_dir.clone(),
            relation_network: p.relation_network.clone(),
            update_check: p.update_check,
            disable_quit_shortcut: p.disable_quit_shortcut,
        }
    }

    fn apply(&self, chat: &mut Chat) {
        let p = &mut chat.preferences;
        p.apply_language |= p.lang != self.lang;
        p.lang = self.lang;
        p.display = self.display;
        chat.send_key = self.send_key;
        p.reading = self.reading.normalized();
        p.image_filename = self.image_filename.clone();
        p.keep_chat_list_search_on_open = self.keep_chat_list_search_on_open;
        crate::media::set_cache_retention(p.reading.chat_image_cache_days);
        p.hide_previews = self.hide_previews;
        p.hide_images = self.hide_images;
        p.hide_avatars = self.hide_avatars;
        if let Some(bridge) = &mut chat.bridge {
            bridge.avatars.set_enabled(!self.hide_avatars);
            bridge.fetch_history_on_open = self.reading.fetch_history_on_open;
            bridge.set_chat_image_concurrency(self.reading.chat_image_concurrency);
        }
        if !self.hide_rail {
            chat.groups.disable_chat_group = false;
        }
        chat.groups.hide_chat_group_sidebar = self.hide_rail;
        chat.groups.disable_chat_group_dot = self.hide_badges;
        chat.groups.count_messages = self.count_messages;
        p.alerts = self.alerts;
        p.quiet_nights = self.quiet_nights;
        p.update_check = self.update_check;
        p.disable_quit_shortcut = self.disable_quit_shortcut;
        p.download_dir = self.download_dir.clone();
        p.relation_network = self.relation_network.clone();
        if chat.bridge.is_some() {
            if self.reading.local_database_mirror {
                if chat.storage.mirror.is_none()
                    && let Err(error) = crate::app::storage::enable(chat)
                {
                    chat.status = format!("本地历史同步未启用：{error}");
                }
            } else {
                crate::app::storage::disable(chat);
            }
        }
        // 发送侧只认已保存的档位：草稿预览不会影响下一次发送。
        IMAGE_QUALITY.store(self.reading.image_quality.code(), Ordering::Relaxed);
    }

    /// 通知与分组计数共用 Reading 上的通知级别：普通会话必须达到门槛。
    /// Off/Direct/All、夜间与显式免打扰保持原语义，@ 不穿透免打扰。
    /// 会话级通知模式与列表/群助手同一套谓词：屏蔽（3）永不提醒；仅提及（2）只在
    /// 「全部」范围下认 @我 与未被静音统计的 @全体，普通消息不按普通未读弹提醒。
    fn allows_alert(&self, room: &Room, hour: u32) -> bool {
        use crate::chat::shell::assistant;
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

fn locale(lang: Language, chat: &Chat) -> Locale {
    match lang {
        Language::Config => chat
            .bridge
            .as_ref()
            .and_then(|bridge| bridge.lang.as_deref())
            .or(chat.preferences.config_lang.as_deref())
            .and_then(|tag| Locale::for_language(tag.trim()))
            .unwrap_or_else(Locale::zh_cn),
        Language::Simplified => Locale::zh_cn(),
        Language::Traditional => Locale::zh_tw(),
        Language::English => Locale::en(),
        Language::Japanese => Locale::ja(),
        Language::Korean => Locale::ko(),
    }
}

impl Preferences {
    pub fn install_update_if_requested(
        &mut self,
        unlocked: bool,
        mode: crate::model::Mode,
    ) -> bool {
        let store = &self.store;
        self.updater.install_requested(unlocked, || {
            crate::app::updater::restart_args(
                mode,
                storage::connected_config_path(store),
                std::env::args_os().skip(1),
            )
        })
    }

    pub fn colors(&self, theme: Theme) -> shell::ChatColors {
        shell::ChatColors::for_display(theme, self.display_preview())
    }

    pub fn display_preview(&self) -> Display {
        self.editor
            .as_ref()
            .map_or(self.display, |e| e.draft.display)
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

/// 顶栏等快捷入口修改已保存偏好：立即应用、写回当前模式配置并刷新界面。
/// 若独立偏好窗口正开着草稿，同一字段也同步写入草稿，避免之后「完成」用旧值盖回；
/// 草稿里其他未保存的编辑保持不变。返回是否实际改动了已保存值或草稿。
pub fn update(ui: &mut Ui<'_>, chat: &mut Chat, mut change: impl FnMut(&mut Settings)) -> bool {
    let before = Settings::current(chat);
    let mut settings = before.clone();
    change(&mut settings);
    settings.normalize();
    let committed_changed = settings != before;
    let mut draft_changed = false;
    if let Some(editor) = chat.preferences.editor.as_mut() {
        let draft_before = editor.draft.clone();
        change(&mut editor.draft);
        editor.draft.normalize();
        draft_changed = editor.draft != draft_before;
    }
    if !committed_changed && !draft_changed {
        return false;
    }
    if committed_changed {
        let old_carry = chat.preferences.committed_reading().carry_draft;
        settings.apply(chat);
        if old_carry != settings.reading.carry_draft {
            crate::chat::composer::drafts::mode_changed(
                chat,
                old_carry,
                settings.reading.carry_draft,
            );
        }
        if settings.display != before.display {
            settings.display.apply(ui);
        }
        chat.preferences.store.save(ui, settings);
    }
    ui.request_repaint();
    true
}

#[cfg(test)]
pub fn bind_storage(chat: &mut Chat, dir: Option<std::path::PathBuf>, connected: bool) {
    storage::bind(chat, dir, connected);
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
        let lang = chat.preferences.lang;
        ui.set_locale(locale(lang, chat));
    }
    if chat.viewer.get(ui.window()).is_none()
        && let Some(font) = Font::shortcut(ui)
    {
        let p = &mut chat.preferences;
        let display = match &mut p.editor {
            Some(editor) => {
                editor.compare_draft();
                &mut editor.draft.display
            }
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
                ui.toast(crate::app::i18n::text(ui).message_count(count));
            } else {
                ui.request_attention(Attention::Informational);
            }
        }
    }
}

pub fn button(ui: &mut Ui<'_>) {
    let tr = crate::app::i18n::text(ui);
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

/// 偏好模态是否正在主窗显示；顶栏提示条避开顶栏，但模态打开时不挤占对话框顶部操作区。
pub fn dialog_open(ui: &Ui<'_>) -> bool {
    ui.is_dialog_open(DIALOG)
}
