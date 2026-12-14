//! 服务端与本地检索：覆盖会话内检索(C04)、全局检索(C05)与按发送者检索(C06)。
//! 服务端分页偏移按原始行数推进，不受本地过滤影响。

mod global;
mod hit;
mod room;
mod sender;

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

pub use crate::chat::lookup::archive::global::*;
pub use crate::chat::lookup::archive::hit::*;
pub use crate::chat::lookup::archive::room::*;
pub use crate::chat::lookup::archive::sender::*;
use crate::chat::lookup::seek;
use crate::ica::{BridgeEvent, types::message::Message as WireMessage};
use crate::model::{Chat, Room};

/// 点击任意检索结果跳转到目标会话并定位原文。
pub fn jump_to_hit(chat: &mut Chat, hit: &Hit, detached: bool) -> Option<usize> {
    let target_index = if let Some(idx) = chat.rooms.iter().position(|r| {
        r.account == hit.account && r.id == hit.room_id && r.remote_id == hit.remote_room_id
    }) {
        idx
    } else {
        chat.open_room(hit.account, hit.remote_room_id, hit.room_name.clone())
            .ok()?
    };
    if !detached && chat.selected != target_index {
        chat.select(target_index);
    }
    seek::start(chat, target_index, hit.target.clone());
    Some(target_index)
}

pub fn check_timeouts(chat: &mut Chat, index: usize) -> Option<Duration> {
    let mut min_wait: Option<Duration> = None;
    if let Some(d) = chat.rooms[index].lookup.archive.check_timeout() {
        min_wait = Some(min_wait.map_or(d, |m| m.min(d)));
    }
    if let Some(req) = &chat.rooms[index].lookup.global.waiting {
        if let Some(d) = req.deadline.checked_duration_since(Instant::now()) {
            min_wait = Some(min_wait.map_or(d, |m| m.min(d)));
        } else {
            advance_global(chat, index);
        }
    }
    if let Some(req) = &chat.rooms[index].lookup.sender.waiting {
        if let Some(d) = req.deadline.checked_duration_since(Instant::now()) {
            min_wait = Some(min_wait.map_or(d, |m| m.min(d)));
        } else if chat.rooms[index].lookup.sender.scope == SenderScope::AllRooms {
            advance_sender_all(chat, index);
        } else {
            let s = &mut chat.rooms[index].lookup.sender;
            s.waiting = None;
            s.error = Some("等待发言记录超时，请重试".into());
        }
    }
    min_wait
}

pub fn account_matches(chat: &Chat, room_account: usize, uin: i64, event: &BridgeEvent) -> bool {
    if let Ok(parsed) = event.bridge_key.parse::<usize>() {
        return room_account == parsed;
    }
    chat.account_uid(room_account) == Some(uin)
}

fn extract_redacted_id(data: &Value) -> Option<&str> {
    data.get("messageId")
        .or_else(|| data.get("msgId"))
        .or_else(|| data.get("_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let name = event.name();
    if !matches!(
        name,
        "searchMessagesResponse"
            | "memberHistoryResponse"
            | "commandFailed"
            | "hideMessage"
            | "deleteMessage"
            | "renewMessage"
    ) {
        return;
    }
    let data = event.payload().get(0).unwrap_or(event.payload());
    let remote_room = data.get("roomId").and_then(Value::as_i64);
    let mut advance_globals = Vec::new();
    let mut advance_senders = Vec::new();

    for index in 0..chat.rooms.len() {
        let room_account = chat.rooms[index].account;
        if !account_matches(chat, room_account, uin, event) {
            continue;
        }
        match name {
            "searchMessagesResponse" => {
                // 1) C04 当前会话检索
                if remote_room == Some(chat.rooms[index].remote_id) {
                    let room_snapshot = Room {
                        id: chat.rooms[index].id,
                        remote_id: chat.rooms[index].remote_id,
                        account: chat.rooms[index].account,
                        name: chat.rooms[index].name.clone(),
                        messages: chat.rooms[index].messages.clone(),
                        ..Default::default()
                    };
                    chat.rooms[index]
                        .lookup
                        .archive
                        .apply_response(&room_snapshot, data);
                }
                // 2) C05 全局检索
                if apply_global_response(&mut chat.rooms[index].lookup.global, data) {
                    advance_globals.push(index);
                }
            }
            "memberHistoryResponse" => {
                if apply_sender_response(&mut chat.rooms[index].lookup.sender, data) {
                    advance_senders.push(index);
                }
            }
            "commandFailed" => {
                let kind = data["kind"].as_str().unwrap_or_default();
                let msg = data["message"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("服务端查询失败，请重试");
                if kind == "searchMessages" {
                    let cur_remote = chat.rooms[index].remote_id;
                    let a = &mut chat.rooms[index].lookup.archive;
                    if a.loading() && remote_room == Some(cur_remote) {
                        a.fail(msg);
                    }
                    let g = &mut chat.rooms[index].lookup.global;
                    if g.waiting
                        .as_ref()
                        .is_some_and(|w| Some(w.remote_id) == remote_room)
                    {
                        g.waiting = None;
                        g.searched_rooms += 1;
                        advance_globals.push(index);
                    }
                } else if kind == "fetchMessagesBySender" {
                    let s = &mut chat.rooms[index].lookup.sender;
                    if s.waiting
                        .as_ref()
                        .is_some_and(|w| Some(w.remote_id) == remote_room)
                    {
                        s.waiting = None;
                        if s.scope == SenderScope::AllRooms {
                            s.searched_rooms += 1;
                            advance_senders.push(index);
                        } else {
                            s.error = Some(msg.into());
                        }
                    }
                }
            }
            "hideMessage" | "deleteMessage" => {
                if let Some(msg_id) = extract_redacted_id(data) {
                    let r = &mut chat.rooms[index];
                    if remote_room.is_none_or(|rid| rid == r.remote_id) {
                        r.lookup.archive.note_redacted(msg_id);
                    }
                    if let Some(rid) = remote_room {
                        r.lookup.global.note_redacted(rid, msg_id);
                        r.lookup.sender.note_redacted(rid, msg_id);
                    }
                }
            }
            "renewMessage" => {
                if let Ok(wire) = WireMessage::deserialize(data)
                    && (wire.deleted || wire.flash || (wire.hide && !wire.reveal))
                {
                    let r = &mut chat.rooms[index];
                    if remote_room.is_none_or(|rid| rid == r.remote_id) {
                        r.lookup.archive.note_redacted(&wire.msg_id);
                    }
                    if let Some(rid) = remote_room {
                        r.lookup.global.note_redacted(rid, &wire.msg_id);
                        r.lookup.sender.note_redacted(rid, &wire.msg_id);
                    }
                }
            }
            _ => {}
        }
    }

    for index in advance_globals {
        advance_global(chat, index);
    }
    for index in advance_senders {
        advance_sender_all(chat, index);
    }
}
