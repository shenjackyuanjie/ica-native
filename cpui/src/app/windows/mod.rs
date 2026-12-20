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

/// 附属窗口与所属会话的登记表，挂在共享的 [`Chat`] 上随模型存活。
///
/// 聊天窗只按稳定本地房间 ID 定位，不缓存消息、草稿或历史锚点；每次绘制再解析到当前下标。
/// 原生窗口关闭后，这里可能短暂保留旧键，由主循环在窗口列表变化时调用 [`Windows::retain`] 清理。
#[derive(Default)]
pub struct Windows {
    chats: HashMap<Window, Detached>,
    /// 已打开的聊天记录检索窗到 `(账号下标, 房间稳定本地 ID)` 的映射，供独立窗按原会话取数。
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

/// 取得主窗或已登记独立聊天窗的输入焦点标志，供获得焦点的交互重新聚焦编辑器。
///
/// 非主窗必须已经由 [`open_at`] 登记，否则会触发内部不变量 panic；会话本身不存在不是合法输入。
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

/// 为 `chat.rooms[index]` 打开或恢复以稳定房间 ID 命名的独立聊天窗，并把该窗焦点置为真。
///
/// `index` 必须是当前有效下标；同名窗已存在时只恢复并聚焦，不创建第二套会话状态。
/// 登记先于原生窗口创建，重复调用不会叠加消息或草稿，关闭后仍回到同一个房间模型。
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

/// 主窗为当前选中会话绘制正文：该房间有独立窗时不绘制嵌入的聊天与输入区，只显示提示和跳转按钮。
///
/// 独立窗读取的是同一个房间对象，所以关闭子窗后草稿、滚动锚点与正在进行的操作都仍在。
/// 分支里只调整主窗的输入焦点标志，不关闭、不迁移也不复制独立窗状态。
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

/// 绘制由 [`index`] 解析出的独立聊天窗；原会话已从模型移除时立即请求关闭该原生窗口。
///
/// 房间模型仍是唯一数据源，本函数只借用它渲染页头和会话正文，不创建账号或会话副本。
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
