//! 默认只检索已加载记录；服务端检索、历史漫游与上下文加载由用户分别发起。

mod archive;
mod roam;
mod seek;
mod view;

#[cfg(test)]
#[path = "lookup/tests/mod.rs"]
mod tests;

use crate::ica::BridgeEvent;
use crate::model::{Chat, Message};
use crate::windows;
use cpui::{IconName, Key, Shortcut, Ui};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    #[default]
    Room,
    Global,
    Sender,
    Roam,
}

#[derive(Default)]
pub struct Lookup {
    open: bool,
    focus: bool,
    query: String,
    loaded: Option<usize>,
    matches: Vec<u64>,
    cursor: usize,
    seek: Option<seek::Seek>,
    pub tools_open: bool,
    pub tools_opening: bool,
    pub tab: Tab,
    pub archive: archive::Archive,
    pub global: archive::GlobalSearch,
    pub sender: archive::SenderSearch,
    pub roam: roam::RoamState,
    pub batch: roam::BatchState,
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
        let tr = crate::i18n::text(ui);
        let input = ui
            .text_input(&mut self.query)
            .placeholder(tr.lookup_placeholder)
            .aria_label(tr.lookup_aria)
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
            ui.text(tr.lookup_no_match).muted().text_sm();
        }

        let previous = ui
            .button(tr.lookup_previous)
            .icon(IconName::ArrowUp)
            .icon_only()
            .ghost()
            .small()
            .tooltip(tr.lookup_previous_tooltip)
            .disabled(count == 0)
            .clicked();
        let next = ui
            .button(tr.lookup_next)
            .icon(IconName::ArrowDown)
            .icon_only()
            .ghost()
            .small()
            .tooltip(tr.lookup_next_tooltip)
            .disabled(count == 0)
            .clicked();
        if ui
            .button(tr.lookup_tools)
            .outline()
            .small()
            .tooltip(tr.lookup_tools_tooltip)
            .clicked()
        {
            self.tools_open = true;
            self.tools_opening = true;
            if !self.query.trim().is_empty() && self.archive.form.keyword.trim().is_empty() {
                self.archive.form.keyword = self.query.trim().to_owned();
            }
        }
        if ui
            .button(tr.lookup_close)
            .icon(IconName::Close)
            .icon_only()
            .ghost()
            .small()
            .tooltip(tr.lookup_close)
            .clicked()
            || (input.focused() && ui.key_pressed(Key::Escape) && ui.take_key(Key::Escape))
        {
            self.open = false;
            self.focus = false;
            self.query.clear();
            self.loaded = None;
            self.matches.clear();
            self.cursor = 0;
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

pub fn open_tools(chat: &mut Chat, index: usize, tab: Tab) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.lookup.tab = tab;
        room.lookup.tools_open = true;
        room.lookup.tools_opening = true;
    }
}

#[allow(dead_code)]
pub fn open_sender(chat: &mut Chat, index: usize, sender_id: i64, name: &str) {
    if let Some(room) = chat.rooms.get_mut(index) {
        let s = &mut room.lookup.sender;
        s.form.selected_id = (sender_id > 0).then_some(sender_id);
        s.form.selected_name = name.to_owned();
        s.form.query = if sender_id > 0 {
            sender_id.to_string()
        } else {
            name.to_owned()
        };
        room.lookup.tab = Tab::Sender;
        room.lookup.tools_open = true;
        room.lookup.tools_opening = true;
    }
    archive::request_sender(chat, index, false);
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

pub fn jump_remote(chat: &mut Chat, index: usize, remote_id: String) {
    seek::start(chat, index, seek::Target::Remote(remote_id));
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    archive::on_event(chat, uin, event);
    roam::on_event(chat, uin, event);
}

pub fn on_reset(chat: &mut Chat, account: usize, _removed: bool) {
    for room in chat.rooms.iter_mut().filter(|r| r.account == account) {
        room.lookup.seek = None;
        if room.lookup.archive.loading() {
            room.lookup.archive.fail("连接已断开，检索中止");
        }
        room.lookup.global.stop();
        room.lookup.sender.stop();
        if room.lookup.roam.fetching() {
            room.lookup.roam.status = roam::RoamStatus::Failed("连接已断开，漫游拉取中止".into());
            room.lookup.roam.deadline = None;
        }
        if room.lookup.batch.running {
            room.lookup.batch.queue.clear();
            room.lookup.batch.current = None;
            room.lookup.batch.current_deadline = None;
            room.lookup.batch.running = false;
            room.lookup.batch.stopped = true;
            room.lookup.batch.notice = Some("连接已断开，批量拉取中止".into());
        }
    }
}

pub fn button(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::i18n::text(ui);
    if ui
        .button(tr.lookup_button)
        .icon(IconName::Search)
        .icon_only()
        .ghost()
        .tooltip(tr.lookup_button_tooltip)
        .clicked()
        && let Some(index) = windows::index(chat, ui.window())
    {
        open(chat, index);
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    let tr = crate::i18n::text(ui);
    let Some(index) = windows::index(chat, ui.window()) else {
        return false;
    };
    if ui.shortcut_pressed(Shortcut::command('f')) {
        open(chat, index);
    }
    if ui.shortcut_pressed(Shortcut::command('h').shift()) {
        open_tools(chat, index, chat.rooms[index].lookup.tab);
    }
    seek::advance(ui, chat, index);
    view::show_dialog(ui, chat, index);
    if !chat.rooms[index].lookup.open {
        return false;
    }
    if chat.rooms[index].lookup.focus {
        *windows::focus(chat, ui.window()) = false;
    }
    let room = &mut chat.rooms[index];
    let compact = ui.available_width() < 560.0;
    let surface = ui.theme().surface;
    let scope = tr.lookup_scope;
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
