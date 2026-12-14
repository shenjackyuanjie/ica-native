//! 结果只更新原会话的待确认操作。消息正文始终服从 Bridge 的脱敏与回推。

use crate::ica::{BridgeEvent, BridgeEventKind as Event};
use crate::message_ops::{Action, Selection};
use crate::model::Chat;
use serde_json::Value;
use std::collections::HashMap;

pub struct Pending {
    pub local: u64,
    pub action: Action,
    pub edit: String,
}

#[derive(Default)]
pub struct ExtraState {
    pub pending: HashMap<String, Pending>,
    pub pending_deletes: HashMap<i64, Vec<String>>,
    pub edits: HashMap<u64, String>,
}

impl Selection {
    pub fn revealing(&self, id: &str) -> bool {
        self.extra
            .pending
            .get(id)
            .is_some_and(|p| p.action == Action::Reveal)
    }
}

pub fn disconnect(chat: &mut Chat, account: usize) {
    for room in chat.rooms.iter_mut().filter(|r| r.account == account) {
        let ops = &mut room.selection;
        ops.dialog = None;
        ops.delayed.clear();
        ops.extra.pending_deletes.clear();
        for (_, pending) in ops.extra.pending.drain() {
            if pending.action == Action::Edit {
                ops.extra.edits.insert(pending.local, pending.edit);
            }
        }
        if let Some(editing) = &mut room.draft.editing {
            editing.sending = false;
        }
    }
}

fn account_matches(chat: &Chat, room_account: usize, uin: i64, event: &BridgeEvent) -> bool {
    if let Ok(parsed) = event.bridge_key.parse::<usize>() {
        return room_account == parsed;
    }
    chat.account_uid(room_account) == Some(uin)
}

pub fn event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);

    if event.name() == "socketApiResponse" {
        let api_event = data["event"].as_str().unwrap_or_default();
        if api_event == "removeMessages" {
            handle_remove_response(chat, uin, event, data);
        } else if api_event == "setMessageReaction" {
            handle_reaction_response(chat, data);
        }
        return;
    }

    if event.name() == "commandFailed" && data["kind"].as_str() == Some("socketApiCall") {
        let api_event = data["event"].as_str().unwrap_or_default();
        if api_event == "removeMessages" {
            for idx in 0..chat.rooms.len() {
                if account_matches(chat, chat.rooms[idx].account, uin, event) {
                    let remote_id = chat.rooms[idx].remote_id;
                    chat.rooms[idx]
                        .selection
                        .extra
                        .pending_deletes
                        .remove(&remote_id);
                }
            }
            chat.status = "删除消息请求失败，请检查连接后重试".into();
        } else if api_event == "setMessageReaction" {
            chat.status = "发送表情回应失败".into();
        }
        return;
    }

    let failure = matches!(event.kind, Event::CommandFailed(_));
    let action = match &event.kind {
        Event::HideMessage(_) => Action::Hide,
        Event::RevealMessage(_) => Action::Reveal,
        Event::DeleteMessage(_) => Action::Recall,
        Event::EditSendResult(_) if data["accepted"].is_boolean() => Action::Edit,
        Event::CommandFailed(_) => match data["kind"].as_str() {
            Some("hideMessage") => Action::Hide,
            Some("revealMessage") => Action::Reveal,
            Some("deleteMessage") => Action::Recall,
            _ => return,
        },
        _ => return,
    };
    let Some(id) = data
        .as_str()
        .or_else(|| data.get("messageId")?.as_str())
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let scope = data.get("roomId").and_then(|v| v.as_i64());
    if scope.is_none()
        && !(data.is_string()
            || (failure && action == Action::Recall && data.get("roomId").is_none()))
    {
        return;
    }

    let mut matched_idx = None;
    let mut ambiguous = false;
    for (idx, r) in chat.rooms.iter().enumerate() {
        if account_matches(chat, r.account, uin, event)
            && scope.is_none_or(|remote| r.remote_id == remote)
            && r.messages.iter().any(|m| m.remote_id == id)
        {
            if matched_idx.is_some() {
                ambiguous = true;
                break;
            }
            matched_idx = Some(idx);
        }
    }
    if ambiguous {
        return;
    }
    let Some(idx) = matched_idx else {
        return;
    };

    let room = &mut chat.rooms[idx];
    let room_name = room.name.clone();
    let room_account = room.account;
    let ops = &mut room.selection;
    let Some(message) = room.messages.iter().find(|m| m.remote_id == id) else {
        return;
    };
    let message_id = message.id;
    let message_system = message.system;

    if !failure && matches!(action, Action::Recall | Action::Hide) {
        ops.ids.remove(&message_id);
        ops.extra.edits.remove(&message_id);
        if ops.dialog.as_ref().is_some_and(|d| d.local == message_id) {
            ops.dialog = None;
        }
    }

    let Some(pending) = ops.extra.pending.get(id) else {
        return;
    };
    if pending.local != message_id {
        return;
    }
    if pending.action != action {
        if !failure && matches!(action, Action::Recall | Action::Hide) {
            ops.extra.pending.remove(id);
        }
        return;
    }
    let Some(pending) = ops.extra.pending.remove(id) else {
        return;
    };

    let status = if failure {
        if action == Action::Edit
            && let Some(editing) = &mut room.draft.editing
            && editing.local_id == message_id
        {
            editing.sending = false;
        }
        "操作提交失败，请核对消息后重试"
    } else if action == Action::Edit {
        if data["accepted"] != true {
            if !message_system {
                ops.extra.edits.insert(message_id, pending.edit);
            }
            if let Some(editing) = &mut room.draft.editing
                && editing.local_id == message_id
            {
                editing.sending = false;
            }
            "编辑重发未确认，请先核对记录；再次编辑可取回草稿"
        } else {
            if room
                .draft
                .editing
                .as_ref()
                .is_some_and(|e| e.local_id == message_id)
            {
                room.draft.editing = None;
                room.draft.text.clear();
                room.draft.clear_attachments();
                room.reply = None;
            }
            if !data["error"].is_null() {
                "Bridge 已接收新消息，但旧消息撤回请求失败，请核对记录"
            } else {
                if !message_system {
                    ops.extra.pending.insert(
                        id.to_owned(),
                        Pending {
                            action: Action::Recall,
                            local: message_id,
                            edit: String::new(),
                        },
                    );
                }
                "Bridge 已接收新消息，送达和撤回以实际记录为准"
            }
        }
    } else if action == Action::Reveal {
        "已收到显示回执，等待原文刷新"
    } else {
        "已收到消息操作回执"
    };
    chat.status = format!("账号 {room_account} · {room_name} · {status}");
}

fn handle_remove_response(chat: &mut Chat, uin: i64, event: &BridgeEvent, data: &Value) {
    let ack = data["ack"].as_array().and_then(|arr| arr.first());
    let ok = ack
        .and_then(|v| v.get("ok"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let err = ack
        .and_then(|v| v.get("error"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let mut next_status = None;
    for idx in 0..chat.rooms.len() {
        if account_matches(chat, chat.rooms[idx].account, uin, event) {
            let remote_id = chat.rooms[idx].remote_id;
            if let Some(ids) = chat.rooms[idx]
                .selection
                .extra
                .pending_deletes
                .remove(&remote_id)
            {
                if ok {
                    chat.rooms[idx]
                        .messages
                        .retain(|m| !ids.contains(&m.remote_id));
                    chat.rooms[idx].lookup.invalidate();
                    next_status = Some(format!("已删除 {} 条消息", ids.len()));
                } else if let Some(err) = &err {
                    next_status = Some(format!("删除消息失败：{err}"));
                }
            }
        }
    }
    if let Some(s) = next_status {
        chat.status = s;
    }
}

fn handle_reaction_response(chat: &mut Chat, data: &Value) {
    if let Some(err) = data["ack"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        chat.status = format!("表情回应失败：{err}");
    }
}
