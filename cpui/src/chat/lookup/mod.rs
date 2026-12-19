//! 默认只检索已加载记录；服务端检索、历史漫游与上下文加载由用户分别发起。

mod archive;
mod roam;
mod seek;
mod view;

#[cfg(test)]
mod tests;

use crate::app::windows;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Message};
pub use archive::{on_removed, on_revealed};
use cpui::{IconName, Key, Options, Shortcut, Ui, Window};
pub use view::show_window;

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SOCKET_REQUEST: AtomicU64 = AtomicU64::new(1);

/// 定位/首未读/标记未读等精确接口共用的请求关联号，避免同一事件名的不同子系统互相串 ACK。
pub fn next_request_id() -> u64 {
    NEXT_SOCKET_REQUEST.fetch_add(1, Ordering::Relaxed).max(1)
}

pub struct UnreadResolve {
    pub request_id: u64,
    pub account: usize,
    pub local_room_id: i64,
    pub remote_room: i64,
    pub unread_count: usize,
    pub last: Option<u64>,
    pub generation: u64,
    /// 为「定位首未读」请求：回包后直接定位；为会话未读分隔线请求时只更新权威 ID。
    pub locate: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Hash)]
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
    focus_tools: bool,
    dates_open: bool,
    picking_sender: bool,
    reset_results: bool,
    located: Option<(i64, seek::Target)>,
    pub tab: Tab,
    pub archive: archive::Archive,
    pub global: archive::Archive,
    pub sender: archive::Archive,
    pub sender_filter: archive::SenderFilter,
    pub roam: roam::RoamState,
    pub batch: roam::BatchState,
    /// 与当前连续历史存在缺口、需要标出断层的消息本地键。
    pub gaps: HashSet<u64>,
    /// Bridge resolveUnreadTargetMessageId 返回的权威首未读远端 ID。
    pub unread_target: Option<String>,
    /// 在途的首未读解析请求。
    pub unread_resolve: Option<UnreadResolve>,
}

impl Lookup {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn dismiss(&mut self) -> bool {
        if !std::mem::take(&mut self.open) {
            return false;
        }
        self.focus = false;
        self.query.clear();
        self.loaded = None;
        self.matches.clear();
        self.cursor = 0;
        true
    }

    pub fn mark_gap_before(&mut self, message_id: u64) {
        self.gaps.insert(message_id);
    }

    pub fn gap_before(&self, message_id: u64) -> bool {
        self.gaps.contains(&message_id)
    }

    /// Bridge 可在原位置更新或隐藏消息，此时长度不一定改变。
    pub fn invalidate(&mut self) {
        self.loaded = None;
    }

    /// 批量或连续定位还在推进时，历史列表不再自行补页，避免两边争用同一次加载。
    pub fn seeking(&self) -> bool {
        self.seek.is_some()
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
            if !m.system
                && !m.hidden
                && (contains(&m.text) || m.file.as_deref().is_some_and(contains))
            {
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

    fn bar(&mut self, ui: &mut Ui<'_>, messages: &[Message], tools: &mut bool) -> Option<u64> {
        let tr = crate::app::i18n::text(ui);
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
            *tools = true;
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
            self.dismiss();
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

pub fn open_tools(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, tab: Tab) {
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    room.lookup.tab = tab;
    room.lookup.focus_tools = true;
    let key = (room.account, room.id);
    let window = Window::named(("chat-history", key));
    chat.windows.searches.insert(window, key);
    ui.open_window(
        window,
        Options::new(format!("聊天记录 · {}", room.name))
            .size(640, 740)
            .min_size(420, 440)
            .resizable(true)
            .centered(),
    );
}

pub fn open_sender(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, sender_id: i64, name: &str) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.lookup.sender.form.keyword.clear();
        let s = &mut room.lookup.sender_filter;
        s.selected_id = (sender_id > 0).then_some(sender_id);
        s.selected_name = name.to_owned();
        s.query = if sender_id > 0 {
            sender_id.to_string()
        } else {
            name.to_owned()
        };
        room.lookup.picking_sender = false;
        room.lookup.reset_results = true;
        open_tools(ui, chat, index, Tab::Sender);
    }
    archive::request(chat, index, Tab::Sender, false);
}

pub fn unread(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    if room.unread == 0 {
        return;
    }
    if chat.is_live() && room.remote_id != 0 && dispatch_unread_resolve(chat, index, true) {
        return;
    }
    let room = &mut chat.rooms[index];
    room.lookup.seek = Some(seek::Seek::new(seek::Target::Unread {
        count: room.unread,
        last: room.messages.last().map(|m| m.id),
    }));
}

/// 选中会话时向其账号请求权威首未读 ID；离线/未连接仍由本地未读边界算法兜底。
pub fn request_unread_target(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    if !chat.is_live() || room.remote_id == 0 || room.unread == 0 || room.manual_unread {
        return;
    }
    dispatch_unread_resolve(chat, index, false);
}

fn dispatch_unread_resolve(chat: &mut Chat, index: usize, locate: bool) -> bool {
    let Some(room) = chat.rooms.get(index) else {
        return false;
    };
    let account = room.account;
    let local_room_id = room.id;
    let remote_room = room.remote_id;
    let unread_count = room.unread;
    let last = room.messages.last().map(|message| message.id);
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    let prior_locate = chat.rooms[index]
        .lookup
        .unread_resolve
        .as_ref()
        .is_some_and(|pending| {
            pending.account == account
                && pending.local_room_id == local_room_id
                && pending.remote_room == remote_room
                && pending.unread_count == unread_count
                && pending.locate
        });
    let locate = locate || prior_locate;
    let request_id = next_request_id();
    let sent = chat
        .dispatch(index, move |room_id| IcaCommand::SocketApiCallTracked {
            event: "resolveUnreadTargetMessageId".into(),
            args: vec![serde_json::json!(room_id), serde_json::json!(unread_count)],
            expect_ack: true,
            request_id,
        })
        .is_ok();
    if !sent {
        return false;
    }
    let lookup = &mut chat.rooms[index].lookup;
    lookup.unread_target = None;
    lookup.unread_resolve = Some(UnreadResolve {
        request_id,
        account,
        local_room_id,
        remote_room,
        unread_count,
        last,
        generation,
        locate,
    });
    true
}

pub fn jump_remote(chat: &mut Chat, index: usize, remote_id: String) {
    seek::start(chat, index, seek::Target::Remote(remote_id));
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    crate::chat::history::auto_fetch::on_event(chat, uin, event);
    archive::on_event(chat, uin, event);
    roam::on_event(chat, uin, event);
    seek::on_event(chat, uin, event);
}

/// 统一解析后的 renewMessage 补丁：同步检索结果中的摘要与遮蔽状态。
pub fn on_renewal(chat: &mut Chat, renewal: &crate::bridge::patch::Renewal) {
    archive::on_renewal(chat, renewal);
}

pub fn on_reset(chat: &mut Chat, account: usize, _removed: bool) {
    crate::chat::history::auto_fetch::on_reset(chat, account);
    for room in chat.rooms.iter_mut().filter(|r| r.account == account) {
        room.lookup.seek = None;
        room.lookup.unread_resolve = None;
        room.lookup.unread_target = None;
        if room.lookup.archive.running() {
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
    let tr = crate::app::i18n::text(ui);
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
    let tr = crate::app::i18n::text(ui);
    let Some(index) = windows::index(chat, ui.window()) else {
        return false;
    };
    // Ctrl+Shift+F 直接打开全局检索窗口；Ctrl+F 仍只在本会话内即时检索。
    if ui.shortcut_pressed(Shortcut::command('f').shift()) {
        open_tools(ui, chat, index, Tab::Global);
    } else if ui.shortcut_pressed(Shortcut::command('f')) {
        open(chat, index);
    }
    if ui.shortcut_pressed(Shortcut::command('h').shift()) {
        open_tools(ui, chat, index, chat.rooms[index].lookup.tab);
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
    let scope = tr.lookup_scope;
    let mut tools = false;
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
                    room.lookup.bar(ui, &room.messages, &mut tools)
                })
            })
    });
    if let Some(id) = target {
        chat.history.jump_to_message(room.id, id);
        ui.request_repaint();
    }
    if tools {
        open_tools(ui, chat, index, Tab::Room);
    }
    false
}
