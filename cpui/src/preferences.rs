//! 账号配置只读。全局偏好按演示 / 连接模式独立保存；只有外观支持临时预览。

mod dialog;
mod storage;
#[cfg(test)]
#[path = "preferences/tests/preferences.rs"]
mod tests;

use chrono::{Local, Timelike};
use cpui::{Appearance, Attention, IconName, Locale, TextScale, Ui, Window};
use serde::{Deserialize, Serialize};

use crate::{composer::SendKey, model::Chat, shell};
pub use dialog::show;
pub use storage::load;

const DIALOG: &str = "preferences";

pub struct Preferences {
    pub hide_previews: bool,
    pub hide_images: bool,
    pub compact: bool,
    pub url_highlight: bool,
    pub pangu_spacing: bool,
    pub download_dir: String,
    pub auto_detect_file_type: bool,
    lang: Language,
    apply_language: bool,
    display: Display,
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
            compact: false,
            url_highlight: true,
            pangu_spacing: false,
            download_dir: String::new(),
            auto_detect_file_type: true,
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

// 明确列出可落盘字段，避免保存会话、Bridge 状态或头像服务授权。
#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    lang: Language,
    display: Display,
    send_key: SendKey,
    compact: bool,
    hide_previews: bool,
    hide_images: bool,
    hide_rail: bool,
    hide_badges: bool,
    alerts: Alerts,
    quiet_nights: bool,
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
#[serde(deny_unknown_fields)]
struct Display {
    dark: bool,
    zoom: Zoom,
    font: Font,
    reduce_motion: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Zoom {
    Small,
    #[default]
    Normal,
    Large,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Font {
    #[default]
    System,
    Normal,
    Large,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Alerts {
    #[default]
    Off,
    Direct,
    All,
}

impl Display {
    fn apply(self, ui: &mut Ui<'_>) {
        let theme = |dark| {
            let mut theme = shell::theme(dark);
            if self.reduce_motion {
                theme.motion = 0.0;
            }
            theme
        };
        ui.set_themes(theme(false), theme(true));
        ui.set_appearance(if self.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        });
        ui.set_text_scale(match self.font {
            Font::System => TextScale::System,
            Font::Normal => TextScale::Fixed(1.0),
            Font::Large => TextScale::Fixed(1.15),
        });
        ui.set_zoom(match self.zoom {
            Zoom::Small => 0.9,
            Zoom::Normal => 1.0,
            Zoom::Large => 1.1,
        });
    }
}

impl Settings {
    fn current(chat: &Chat) -> Self {
        let p = &chat.preferences;
        Self {
            lang: p.lang,
            display: Display {
                dark: chat.dark,
                ..p.display
            },
            send_key: chat.send_key,
            compact: p.compact,
            hide_previews: p.hide_previews,
            hide_images: p.hide_images,
            hide_rail: chat.groups.disable_chat_group || chat.groups.hide_chat_group_sidebar,
            hide_badges: chat.groups.disable_chat_group_dot,
            alerts: p.alerts,
            quiet_nights: p.quiet_nights,
        }
    }

    fn apply(self, chat: &mut Chat) {
        let p = &mut chat.preferences;
        p.apply_language |= p.lang != self.lang;
        p.lang = self.lang;
        p.display = self.display;
        chat.dark = self.display.dark;
        chat.send_key = self.send_key;
        p.compact = self.compact;
        p.hide_previews = self.hide_previews;
        p.hide_images = self.hide_images;
        if !self.hide_rail {
            chat.groups.disable_chat_group = false;
        }
        chat.groups.hide_chat_group_sidebar = self.hide_rail;
        chat.groups.disable_chat_group_dot = self.hide_badges;
        p.alerts = self.alerts;
        p.quiet_nights = self.quiet_nights;
    }

    fn allows_alert(self, group: bool, muted: bool, hour: u32) -> bool {
        !muted
            && (!self.quiet_nights || (8..22).contains(&hour))
            && match self.alerts {
                Alerts::Off => false,
                Alerts::Direct => !group,
                Alerts::All => true,
            }
    }
}

/// 仅实时来信触发，不从历史加载、未读计数或窗口重绘推断。
pub fn incoming(chat: &mut Chat, index: usize) {
    if let Some(room) = chat.rooms.get(index)
        && Settings::current(chat).allows_alert(room.group, room.muted, Local::now().hour())
    {
        chat.preferences.pending = chat.preferences.pending.saturating_add(1);
    }
}

/// 主窗、独立聊天窗与图片查看器共享 CPUI 外观；侧栏与输入栏快捷修改也要保存。
pub fn sync(ui: &mut Ui<'_>, chat: &mut Chat) {
    if std::mem::take(&mut chat.preferences.apply_language) {
        ui.set_locale(chat.preferences.lang.locale(chat));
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
        ui.open_dialog(DIALOG);
    }
}
