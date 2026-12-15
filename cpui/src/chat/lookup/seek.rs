//! 定位只推进当前窗口的当前会话。在线优先用内存命中与 fetchMessagesAround 定点加载，
//! 离线或旧桥不支持时回退逐页加载；默认每五页暂停，可切为连续定位。

use serde::Deserialize;
use serde_json::{Value, json};

use crate::ica::{BridgeEvent, IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Room};
use cpui::Ui;

use super::{UnreadResolve, next_request_id};

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Unread { count: usize, last: Option<u64> },
    Local(u64),
    Remote(String),
}

impl Target {
    fn position(&mut self, room: &Room) -> Option<usize> {
        match self {
            Self::Unread { count, last } => {
                let tail = *last.get_or_insert(room.messages.last()?.id);
                let end = room.messages.iter().rposition(|m| m.id == tail)?;
                room.messages[..=end]
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, message)| !message.system && !message.hidden && !message.mine)
                    .nth(count.saturating_sub(1))
                    .map(|(index, _)| index)
            }
            Self::Local(id) => room
                .messages
                .iter()
                .position(|m| m.id == *id && !m.system && !m.hidden),
            Self::Remote(remote_id) => room.messages.iter().position(|m| {
                !remote_id.is_empty() && m.remote_id == *remote_id && !m.system && !m.hidden
            }),
        }
    }
}

pub struct AroundRequest {
    pub request_id: u64,
    pub account: usize,
    pub local_room_id: i64,
    pub remote_room: i64,
    pub message_id: String,
    pub generation: u64,
}

pub fn start(chat: &mut Chat, index: usize, target: Target) {
    if chat.rooms.get(index).is_none() {
        return;
    }
    let mut seek = Seek::new(target);
    let hit = chat.rooms.get_mut(index).and_then(|room| {
        let pos = seek.target.position(room)?;
        Some((room.id, room.messages[pos].id))
    });
    if let Some((room_id, message_id)) = hit {
        chat.history.jump_to_message(room_id, message_id);
        if let Some(room) = chat.rooms.get_mut(index) {
            room.lookup.seek = None;
        }
        return;
    }
    if matches!(seek.target, Target::Remote(_)) && chat.is_live() {
        request_around(chat, index, &mut seek);
    }
    if let Some(room) = chat.rooms.get_mut(index) {
        room.lookup.seek = Some(seek);
    }
}

fn request_around(chat: &mut Chat, index: usize, seek: &mut Seek) -> bool {
    let Some(room) = chat.rooms.get(index) else {
        return false;
    };
    let Target::Remote(message_id) = seek.target.clone() else {
        return false;
    };
    let account = room.account;
    let local_room_id = room.id;
    let remote_room = room.remote_id;
    if remote_room == 0 || message_id.is_empty() || chat.bridge.is_none() {
        return false;
    }
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    let request_id = next_request_id();
    let target = message_id.clone();
    let sent = chat
        .dispatch(index, move |room_id| IcaCommand::SocketApiCallTracked {
            event: "fetchMessagesAround".into(),
            args: vec![json!(room_id), json!(target), json!(20), json!(20)],
            expect_ack: true,
            request_id,
        })
        .is_ok();
    if !sent {
        return false;
    }
    seek.around = Some(AroundRequest {
        request_id,
        account,
        local_room_id,
        remote_room,
        message_id,
        generation,
    });
    true
}

#[derive(PartialEq, Eq)]
enum Mode {
    Batch,
    Paused,
    Continuous,
}

pub struct Seek {
    target: Target,
    before: Option<u64>,
    pages: usize,
    mode: Mode,
    around: Option<AroundRequest>,
}

impl Seek {
    pub fn new(target: Target) -> Self {
        Self {
            target,
            before: None,
            pages: 0,
            mode: Mode::Batch,
            around: None,
        }
    }
}

pub fn advance(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let room = &mut chat.rooms[index];
    let Some(mut seek) = room.lookup.seek.take() else {
        return;
    };
    let pending = seek.around.is_some();
    if !pending && !room.loading && seek.mode != Mode::Paused {
        if let Some(pos) = seek.target.position(room) {
            let m = &room.messages[pos];
            chat.history.jump_to_message(room.id, m.id);
            ui.request_repaint();
            return;
        }
        if !room.has_older {
            ui.toast("已到最早记录，未找到目标").warning();
            return;
        }
        let first = room.messages.first().map(|m| m.id);
        if seek.pages > 0 && first == seek.before {
            ui.toast("未能加载更早的记录，请重新定位").warning();
            return;
        }
        if seek.mode == Mode::Batch && seek.pages > 0 && seek.pages.is_multiple_of(5) {
            seek.mode = Mode::Paused;
        }
    }
    let mut cancel = false;
    ui.row()
        .w_fill()
        .px(10)
        .gap(6)
        .items_center()
        .h(38)
        .children(|ui| {
            let label = if pending {
                "正在定位…".to_owned()
            } else if seek.mode == Mode::Paused {
                format!("已加载 {} 页", seek.pages)
            } else if seek.mode == Mode::Continuous {
                format!("持续定位中 · 第 {} 页", seek.pages.max(1))
            } else {
                "正在定位…".to_owned()
            };
            ui.text(label).text_sm().muted().truncate();
            if !pending
                && seek.mode == Mode::Paused
                && ui
                    .button("继续定位")
                    .small()
                    .tooltip("再加载 5 页")
                    .clicked()
            {
                seek.mode = Mode::Batch;
            }
            if !pending
                && seek.mode != Mode::Continuous
                && ui
                    .button("一直定位")
                    .small()
                    .primary()
                    .tooltip("逐页查找到目标或最早记录，可随时取消")
                    .clicked()
            {
                seek.mode = Mode::Continuous;
            }
            ui.spacer();
            cancel = ui.button("取消定位").ghost().small().clicked();
        });
    if cancel {
        ui.request_repaint();
        return;
    }
    let load = !pending && !room.loading && seek.mode != Mode::Paused;
    if load {
        seek.before = room.messages.first().map(|m| m.id);
        seek.pages += 1;
    }
    room.lookup.seek = Some(seek);
    if load {
        chat.load_older_at(index);
        ui.request_repaint();
    }
}

fn event_account(chat: &Chat, uin: i64, event: &BridgeEvent) -> Option<usize> {
    if let Ok(account) = event.bridge_key.parse::<usize>() {
        return Some(account);
    }
    chat.rooms
        .iter()
        .find(|room| chat.account_uid(room.account) == Some(uin))
        .map(|room| room.account)
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let name = event.name();
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    let Some(account) = event_account(chat, uin, event) else {
        return;
    };
    if name == "socketApiResponse" {
        match data["event"].as_str() {
            Some("fetchMessagesAround") => handle_around_response(chat, account, data),
            Some("resolveUnreadTargetMessageId") => handle_unread_response(chat, account, data),
            _ => {}
        }
    } else if name == "commandFailed" && data["kind"].as_str() == Some("socketApiCall") {
        let request_id = data["requestId"].as_u64();
        match data["event"].as_str() {
            Some("fetchMessagesAround") => fallback_around(chat, account, request_id),
            Some("resolveUnreadTargetMessageId") => {
                fallback_unread(chat, account, request_id);
            }
            _ => {}
        }
    }
}

fn take_around(
    chat: &mut Chat,
    account: usize,
    request_id: Option<u64>,
) -> Option<(usize, AroundRequest)> {
    for index in 0..chat.rooms.len() {
        if chat.rooms[index].account != account {
            continue;
        }
        let matches = chat.rooms[index]
            .lookup
            .seek
            .as_ref()
            .and_then(|seek| seek.around.as_ref())
            .is_some_and(|request| {
                request.account == account && request_id.is_none_or(|id| request.request_id == id)
            });
        if !matches {
            continue;
        }
        let request = chat.rooms[index]
            .lookup
            .seek
            .as_mut()
            .and_then(|seek| seek.around.take())?;
        return Some((index, request));
    }
    None
}

fn parse_around_ack(data: &Value) -> Option<Vec<WireMessage>> {
    let raw = data.get("ack")?.as_array()?;
    let items = if raw.len() == 1 && raw[0].is_array() {
        raw[0].as_array()?
    } else {
        raw
    };
    let mut page = Vec::new();
    for item in items {
        if let Ok(message) = WireMessage::deserialize(item) {
            page.push(message);
        }
    }
    Some(page)
}

fn handle_around_response(chat: &mut Chat, account: usize, data: &Value) {
    let Some((index, request)) = take_around(chat, account, data["requestId"].as_u64()) else {
        return;
    };
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    if generation != request.generation
        || chat.rooms[index].id != request.local_room_id
        || chat.rooms[index].remote_id != request.remote_room
    {
        fallback_after_around(chat, index);
        return;
    }
    let Some(page) = parse_around_ack(data) else {
        fallback_after_around(chat, index);
        return;
    };
    if page.is_empty()
        || !page
            .iter()
            .any(|message| message.msg_id == request.message_id)
    {
        chat.rooms[index].lookup.seek = None;
        chat.status = "找不到该消息".into();
        return;
    }
    let merged = chat.bridge.as_mut().is_some_and(|bridge| {
        bridge.merge_around(
            &mut chat.rooms,
            account,
            request.local_room_id,
            request.remote_room,
            page,
        )
    });
    if !merged {
        fallback_after_around(chat, index);
        return;
    }
    let Some(mut seek) = chat.rooms[index].lookup.seek.take() else {
        return;
    };
    let Some(pos) = seek.target.position(&chat.rooms[index]) else {
        chat.rooms[index].lookup.seek = None;
        chat.status = "目标消息不可见或已不存在".into();
        return;
    };
    let room_id = chat.rooms[index].id;
    let message_id = chat.rooms[index].messages[pos].id;
    chat.history.jump_to_message(room_id, message_id);
    chat.rooms[index].lookup.seek = None;
}

fn fallback_around(chat: &mut Chat, account: usize, request_id: Option<u64>) {
    let Some((index, _)) = take_around(chat, account, request_id) else {
        return;
    };
    fallback_after_around(chat, index);
}

fn fallback_after_around(chat: &mut Chat, index: usize) {
    if let Some(room) = chat.rooms.get_mut(index)
        && let Some(seek) = room.lookup.seek.as_mut()
    {
        seek.around = None;
        seek.mode = Mode::Batch;
    }
}

fn take_unread_resolve(
    chat: &mut Chat,
    account: usize,
    request_id: Option<u64>,
) -> Option<(usize, UnreadResolve)> {
    for index in 0..chat.rooms.len() {
        if chat.rooms[index].account != account {
            continue;
        }
        let matches = chat.rooms[index]
            .lookup
            .unread_resolve
            .as_ref()
            .is_some_and(|pending| {
                pending.account == account && request_id.is_none_or(|id| pending.request_id == id)
            });
        if !matches {
            continue;
        }
        let pending = chat.rooms[index].lookup.unread_resolve.take()?;
        return Some((index, pending));
    }
    None
}

fn ack_first_scalar(value: &Value) -> Option<&Value> {
    if let Some(items) = value.as_array() {
        for item in items {
            if let Some(found) = ack_first_scalar(item) {
                return Some(found);
            }
        }
        return None;
    }
    Some(value)
}

fn ack_message_id(data: &Value) -> Option<String> {
    let ack = data.get("ack")?;
    match ack_first_scalar(ack)? {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

fn handle_unread_response(chat: &mut Chat, account: usize, data: &Value) {
    let Some((index, pending)) = take_unread_resolve(chat, account, data["requestId"].as_u64())
    else {
        return;
    };
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    if generation != pending.generation {
        if pending.locate {
            fallback_unread_seek(chat, index, &pending);
        }
        return;
    }
    if chat.rooms[index].id != pending.local_room_id
        || chat.rooms[index].remote_id != pending.remote_room
    {
        return;
    }
    if let Some(target) = ack_message_id(data) {
        chat.rooms[index].lookup.unread_target = Some(target.clone());
        if pending.locate {
            start(chat, index, Target::Remote(target));
        }
    } else if pending.locate {
        fallback_unread_seek(chat, index, &pending);
    }
}

fn fallback_unread(chat: &mut Chat, account: usize, request_id: Option<u64>) {
    let Some((index, pending)) = take_unread_resolve(chat, account, request_id) else {
        return;
    };
    if pending.locate {
        fallback_unread_seek(chat, index, &pending);
    }
}

fn fallback_unread_seek(chat: &mut Chat, index: usize, pending: &UnreadResolve) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.lookup.seek = Some(Seek::new(Target::Unread {
            count: pending.unread_count,
            last: pending.last,
        }));
    }
}
