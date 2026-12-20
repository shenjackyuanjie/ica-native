//! 独立聊天窗只记录会话键和焦点。消息、草稿与历史锚点始终归属原会话。

#[cfg(test)]
#[path = "tests/windows.rs"]
mod tests;

use std::collections::HashMap;

use cpui::{IconName, Options, Ui, Window};

use crate::{
    chat::composer, chat::groups, chat::history, chat::lookup, chat::message_ops, chat::shell,
    directory, model::Chat,
};

#[derive(Default)]
pub struct Windows {
    chats: HashMap<Window, Detached>,
    pub searches: HashMap<Window, (usize, i64)>,
}

struct Detached {
    room_id: i64,
    focus: bool,
}

/// 原生窗口统一用这里构造选项，默认使用内嵌的 Icalingua++ 图标。
pub fn options(title: impl Into<String>) -> Options {
    let mut options = Options::new(title);
    options.icon = crate::app::startup::icon();
    options
}

/// 让嵌入面板的弹出按钮共享图标和可访问名称。
pub fn popout_button(ui: &mut Ui<'_>) -> bool {
    let label = crate::app::i18n::text(ui).preferences_popout;
    ui.button(label)
        .ghost()
        .icon(IconName::ExternalLink)
        .icon_only()
        .tooltip(label)
        .clicked()
}

impl Windows {
    /// 指定会话是否有独立聊天窗占用输入区；平移草稿不能从独立窗手里抽走编辑内容。
    pub fn has_room(&self, room_id: i64) -> bool {
        self.chats.values().any(|chat| chat.room_id == room_id)
    }

    /// 丢掉已关闭的窗口记录，返回是否有游离聊天窗或检索窗被移除。
    pub fn retain(&mut self, open: &[Window]) -> bool {
        let before = self.searches.len() + self.chats.len();
        self.searches.retain(|window, _| open.contains(window));
        self.chats.retain(|window, _| open.contains(window));
        before != self.searches.len() + self.chats.len()
    }
}

fn window(room_id: i64) -> Window {
    Window::named(("chat", room_id))
}

/// 列表可能重排；子窗口找不到原会话时绝不能回退到主窗口的发送目标。
pub fn index(chat: &Chat, window: Window) -> Option<usize> {
    if window == Window::MAIN {
        return chat.main_room_index();
    }
    let id = chat.windows.chats.get(&window)?.room_id;
    chat.rooms.iter().position(|room| room.id == id)
}

pub fn focus(chat: &mut Chat, window: Window) -> &mut bool {
    if window == Window::MAIN {
        return &mut chat.focus_composer;
    }
    &mut chat
        .windows
        .chats
        .get_mut(&window)
        .expect("已解析聊天窗口")
        .focus
}

pub fn detached(ui: &Ui<'_>, chat: &Chat) -> bool {
    is_open(ui, chat.room().id)
}

pub fn is_open(ui: &Ui<'_>, room_id: i64) -> bool {
    ui.is_window_open(window(room_id))
}

pub fn open(ui: &mut Ui<'_>, chat: &mut Chat) {
    open_at(ui, chat, chat.selected);
}

pub fn open_at(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let room = &chat.rooms[index];
    let room_id = room.id;
    let key = window(room_id);
    let name = groups::room_name(room, chat.preferences.reading().clean_group_names);
    let options = options(name.as_ref())
        .size(760, 720)
        .min_size(380, 480)
        .locale(ui.locale());
    chat.windows.chats.insert(
        key,
        Detached {
            room_id,
            focus: true,
        },
    );
    // CPUI 对已存在的同名窗口执行恢复并聚焦，不创建第二份编辑器。
    ui.open_window(key, options);
}

/// 主窗在子窗存在时让出编辑器；关闭后沿用同一份草稿和锚点。
pub fn body(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    if detached(ui, chat) {
        chat.focus_composer = !chat.shell.list_open;
        ui.column().fill().center().gap(12).children(|ui| {
            ui.icon(IconName::ExternalLink).size(30);
            ui.text(tr.windows_detached_hint).muted();
            if ui.button(tr.windows_go_detached).outline().clicked() {
                open(ui, chat);
            }
        });
    } else {
        conversation(ui, chat, chat.selected);
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    let Some(index) = index(chat, ui.window()) else {
        ui.close_window();
        return;
    };
    directory::ensure_group_info(chat, index);
    let t = ui.theme();
    ui.column().fill().bg(t.background).children(|ui| {
        ui.row()
            .w_fill()
            .h(62)
            .px(16)
            .gap(10)
            .bg(t.surface)
            .children(|ui| {
                let room = &chat.rooms[index];
                let name = groups::room_name(room, chat.preferences.reading().clean_group_names);
                let subtitle = directory::room_subtitle(chat, room, tr);
                ui.set_title(name.as_ref());
                shell::room_avatar(ui, chat, room, 36.0);
                ui.column().w_fill().gap(3).children(|ui| {
                    ui.text(name.as_ref()).font_semibold().truncate();
                    ui.text(subtitle).text_sm().muted().truncate();
                });
                lookup::button(ui, chat);
                shell::options(ui, chat, index);
                if ui
                    .button(tr.windows_merge_main)
                    .ghost()
                    .icon(IconName::PanelRight)
                    .icon_only()
                    .tooltip(tr.windows_merge_main)
                    .clicked()
                {
                    ui.close_window();
                }
            });
        if chat.bridge.is_some() {
            ui.row()
                .w_fill()
                .muted()
                .gap(8)
                .px(16)
                .children(|ui| shell::status_line(ui, chat, index));
        }
        conversation(ui, chat, index);
    });
}

fn conversation(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    if lookup::show(ui, chat) {
        return;
    }
    composer::faces::show_layout(ui, chat, index, |ui, chat| {
        ui.column().fill().children(|ui| {
            ui.column().fill().children(|ui| history::show(ui, chat));
            if message_ops::show(ui, chat) {
                return;
            }
            let footer = chat.preferences.colors(ui.theme()).footer;
            crate::media::voice::show_composer(ui, chat, index);
            ui.column()
                .w_fill()
                .h(composer::height(&chat.rooms[index]))
                .bg(footer)
                .children(|ui| composer::show(ui, chat));
        });
    });
}
