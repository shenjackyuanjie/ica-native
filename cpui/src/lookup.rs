//! 默认只检索已加载记录；历史查询和上下文加载由用户分别发起。

mod seek;

#[cfg(test)]
#[path = "lookup/tests/mod.rs"]
mod tests;

use crate::ica::BridgeEvent;
use crate::model::{Chat, Message};
use crate::windows;
use cpui::{IconName, Key, Shortcut, Ui};

#[derive(Default)]
pub struct Lookup {
    open: bool,
    focus: bool,
    query: String,
    loaded: Option<usize>,
    matches: Vec<u64>,
    cursor: usize,
    seek: Option<seek::Seek>,
}

impl Lookup {
    /// Bridge 可在原位置更新或隐藏消息，此时长度不一定改变。
    pub fn invalidate(&mut self) {
        self.loaded = None;
    }

    fn refresh(&mut self, messages: &[Message], changed: bool) {
        if !changed && self.loaded == Some(messages.len()) {
            return;
        }
        let current = self.matches.get(self.cursor).copied();
        self.loaded = Some(messages.len());
        self.matches.clear();
        let needle = self.query.trim().to_lowercase();
        if needle.is_empty() {
            return;
        }
        let contains = |s: &str| s.contains(&needle) || s.to_lowercase().contains(&needle);
        for m in messages {
            if !m.system && (contains(&m.text) || m.file.as_deref().is_some_and(contains)) {
                self.matches.push(m.id);
            }
        }
        // 从最新一条开始；加载更早消息或收到推送时保持当前位置。
        self.cursor = if !changed
            && let Some(id) = current
            && let Some(index) = self.matches.iter().position(|&item| item == id)
        {
            index
        } else {
            self.matches.len().saturating_sub(1)
        };
    }

    fn bar(&mut self, ui: &mut Ui<'_>, messages: &[Message]) -> Option<u64> {
        let input = ui
            .text_input(&mut self.query)
            .placeholder("正文或文件名")
            .aria_label("搜索已加载消息")
            .clearable()
            .w_fill()
            .h(34)
            .response();
        if std::mem::take(&mut self.focus) {
            ui.focus(&input);
        }
        self.refresh(messages, input.changed());
        let count = self.matches.len();
        if count > 0 {
            ui.text(format!("{} / {}", self.cursor + 1, count))
                .tabular_nums(true)
                .text_sm();
        } else if !self.query.trim().is_empty() {
            ui.text("无匹配").muted().text_sm();
        }

        let previous = ui
            .button("上一条匹配")
            .icon(IconName::ArrowUp)
            .icon_only()
            .ghost()
            .small()
            .tooltip("上一条匹配 · Enter")
            .disabled(count == 0)
            .clicked();
        let next = ui
            .button("下一条匹配")
            .icon(IconName::ArrowDown)
            .icon_only()
            .ghost()
            .small()
            .tooltip("下一条匹配 · Shift+Enter")
            .disabled(count == 0)
            .clicked();
        if ui
            .button("关闭搜索")
            .icon(IconName::Close)
            .icon_only()
            .ghost()
            .small()
            .tooltip("关闭搜索")
            .clicked()
            || (input.focused() && ui.key_pressed(Key::Escape) && ui.take_key(Key::Escape))
        {
            *self = Self::default();
            ui.request_repaint();
            return None;
        }

        if input.submitted() {
            ui.take_key(Key::Enter);
        }
        if count == 0 {
            return None;
        }
        if previous || (input.submitted() && !ui.input().shift) {
            self.cursor = (self.cursor + count - 1) % count;
        } else if next || input.submitted() {
            self.cursor = (self.cursor + 1) % count;
        } else if !input.changed() {
            return None;
        }
        Some(self.matches[self.cursor])
    }
}

pub fn open(chat: &mut Chat, index: usize) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.lookup.open = true;
        room.lookup.focus = true;
    }
}

pub fn unread(chat: &mut Chat, index: usize) {
    if let Some(room) = chat.rooms.get_mut(index)
        && room.unread > 0
    {
        room.lookup.seek = Some(seek::Seek::new(seek::Target::Unread {
            count: room.unread,
            last: room.messages.last().map(|m| m.id),
        }));
    }
}

pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}

pub fn on_reset(_chat: &mut Chat, _account: usize, _removed: bool) {}

pub fn button(ui: &mut Ui<'_>, chat: &mut Chat) {
    if ui
        .button("搜索聊天记录")
        .icon(IconName::Search)
        .icon_only()
        .ghost()
        .tooltip("搜索已加载消息 · Ctrl+F")
        .clicked()
        && let Some(index) = windows::index(chat, ui.window())
    {
        open(chat, index);
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    let Some(index) = windows::index(chat, ui.window()) else {
        return false;
    };
    if ui.shortcut_pressed(Shortcut::command('f')) {
        open(chat, index);
    }
    seek::advance(ui, chat, index);
    if !chat.rooms[index].lookup.open {
        return false;
    }
    if chat.rooms[index].lookup.focus {
        *windows::focus(chat, ui.window()) = false;
    }
    let room = &mut chat.rooms[index];
    let compact = ui.available_width() < 560.0;
    let surface = ui.theme().surface;
    let scope = "仅搜索本会话已加载消息";
    let target = ui.key(("lookup", room.id), |ui| {
        ui.column()
            .w_fill()
            .bg(surface)
            .px(12)
            .gap(4)
            .pb(8)
            .children(|ui| {
                if compact {
                    ui.text(scope).text_sm().muted();
                }
                ui.row().w_fill().gap(5).items_center().children(|ui| {
                    if !compact {
                        ui.text(scope).text_sm().muted();
                    }
                    room.lookup.bar(ui, &room.messages)
                })
            })
    });
    if let Some(id) = target {
        chat.history.jump_to_message(room.id, id);
        ui.request_repaint();
    }
    false
}
