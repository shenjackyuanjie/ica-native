//! 结果只更新原会话的待确认操作。消息正文始终服从 Bridge 的脱敏与回推。

use crate::chat::message_ops::{Action, Selection};
use crate::ica::{
    BridgeEvent, BridgeEventKind as Event, IcaCommand, types::message::Message as WireMessage,
};
use crate::model::{Chat, Message, Room};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_VISIBILITY_REQUEST: AtomicU64 = AtomicU64::new(1);

/// 隐藏/恢复乐观更新前的快照：失败或断线时恢复原消息、引用与摘要状态。
#[derive(Clone)]
pub struct VisibilityRollback {
    pub message: Message,
    pub quotes: Vec<QuoteSnapshot>,
    pub reply: Option<Message>,
}

#[derive(Clone)]
pub struct QuoteSnapshot {
    pub id: u64,
    pub quote: Option<String>,
    pub quote_author: Option<String>,
    pub quote_id: Option<String>,
}

pub struct Pending {
    pub local: u64,
    pub action: Action,
    pub edit: String,
    pub rollback: Option<Box<VisibilityRollback>>,
    /// 受保护隐藏的正文已清空，恢复命令发送成功后还需定点拉取原文。
    pub needs_fetch: bool,
    /// 已发出定点拉取，等待回执。
    pub fetching: bool,
}

pub struct VisibilityFetch {
    pub local_room_id: i64,
    pub remote_room: i64,
    pub remote_message: String,
    pub generation: u64,
}

#[derive(Default)]
pub struct ExtraState {
    pub pending: HashMap<String, Pending>,
    pub pending_deletes: HashMap<i64, Vec<String>>,
    pub edits: HashMap<u64, String>,
    pub fetches: HashMap<u64, VisibilityFetch>,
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
    let mut rollbacks: Vec<(i64, String, VisibilityRollback)> = Vec::new();
    for room in chat.rooms.iter_mut().filter(|r| r.account == account) {
        let ops = &mut room.selection;
        ops.dialog = None;
        ops.delayed.clear();
        ops.extra.pending_deletes.clear();
        ops.extra.fetches.clear();
        for (remote_id, pending) in ops.extra.pending.drain() {
            match pending.action {
                Action::Edit => {
                    ops.extra.edits.insert(pending.local, pending.edit);
                }
                Action::Hide | Action::Reveal => {
                    if let Some(rollback) = pending.rollback {
                        rollbacks.push((room.id, remote_id, *rollback));
                    }
                }
                Action::Recall => {}
            }
        }
        if let Some(editing) = &mut room.draft.editing {
            editing.sending = false;
        }
    }
    for (room_id, remote_id, rollback) in rollbacks {
        if let Some(index) = chat
            .rooms
            .iter()
            .position(|room| room.account == account && room.id == room_id)
        {
            restore_rollback(chat, index, &remote_id, rollback);
            chat.status = "连接已中断，未确认的隐藏/显示操作已回滚".into();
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
        } else if api_event == "fetchMessagesAround" {
            handle_visibility_fetch(chat, uin, event, data);
        }
        return;
    }

    if event.name() == "commandFailed" && data["kind"].as_str() == Some("socketApiCall") {
        let api_event = data["event"].as_str().unwrap_or_default();
        if api_event == "removeMessages" {
            if let Some(account) = response_account(chat, uin, event) {
                let _ = take_pending_deletes(chat, account);
            }
            chat.status = "删除消息请求失败，请检查连接后重试".into();
        } else if api_event == "setMessageReaction" {
            chat.status = "发送表情回应失败".into();
        } else if api_event == "fetchMessagesAround" {
            handle_visibility_fetch_failed(chat, uin, event, data);
        }
        return;
    }

    if event.name() == "messageVisibilityResult" && data["sent"] == true {
        let action = match data["kind"].as_str() {
            Some("hideMessage") => Action::Hide,
            Some("revealMessage") => Action::Reveal,
            _ => return,
        };
        visibility_success(chat, uin, event, data, action);
        return;
    }

    if matches!(event.kind, Event::HideMessage(_) | Event::RevealMessage(_)) {
        let action = if matches!(event.kind, Event::HideMessage(_)) {
            Action::Hide
        } else {
            Action::Reveal
        };
        visibility_success(chat, uin, event, data, action);
        return;
    }

    if matches!(event.kind, Event::CommandFailed(_)) {
        let action = match data["kind"].as_str() {
            Some("hideMessage") => Some(Action::Hide),
            Some("revealMessage") => Some(Action::Reveal),
            _ => None,
        };
        if let Some(action) = action {
            visibility_failure(chat, uin, event, data, action);
            return;
        }
    }

    let failure = matches!(event.kind, Event::CommandFailed(_));
    let action = match &event.kind {
        Event::DeleteMessage(_) => Action::Recall,
        Event::EditSendResult(_) if data["accepted"].is_boolean() => Action::Edit,
        Event::CommandFailed(_) => match data["kind"].as_str() {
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

    if !failure && action == Action::Recall {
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
        if !failure && action == Action::Recall {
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
        if data["accepted"] == true {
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
            if data["error"].is_null() {
                if !message_system {
                    ops.extra.pending.insert(
                        id.to_owned(),
                        Pending {
                            action: Action::Recall,
                            local: message_id,
                            edit: String::new(),
                            rollback: None,
                            needs_fetch: false,
                            fetching: false,
                        },
                    );
                }
                "Bridge 已接收新消息，送达和撤回以实际记录为准"
            } else {
                "Bridge 已接收新消息，但旧消息撤回请求失败，请核对记录"
            }
        } else {
            if !message_system {
                ops.extra.edits.insert(message_id, pending.edit);
            }
            if let Some(editing) = &mut room.draft.editing
                && editing.local_id == message_id
            {
                editing.sending = false;
            }
            "编辑重发未确认，请先核对记录；再次编辑可取回草稿"
        }
    } else {
        "已收到消息操作回执"
    };
    chat.status = format!("账号 {room_account} · {room_name} · {status}");
}

/// 回包属于哪个账号：优先事件自带的连接序号（bridge_key），缺失时按 UIN 反查。
fn response_account(chat: &Chat, uin: i64, event: &BridgeEvent) -> Option<usize> {
    if let Ok(account) = event.bridge_key.parse::<usize>() {
        return Some(account);
    }
    chat.rooms
        .iter()
        .find(|room| chat.account_uid(room.account) == Some(uin))
        .map(|room| room.account)
}

/// 取走某账号唯一在途的批量删除请求。回包不带 roomId，因此派发端按账号单飞，
/// 这里按账号取回绑定的请求上下文；若真出现第二份残留（旧状态/异常），只清掉，不当成成功。
fn take_pending_deletes(chat: &mut Chat, account: usize) -> Option<(usize, Vec<String>)> {
    let mut found: Option<(usize, Vec<String>)> = None;
    for idx in 0..chat.rooms.len() {
        if chat.rooms[idx].account != account {
            continue;
        }
        let remote = chat.rooms[idx].remote_id;
        let ids = chat.rooms[idx]
            .selection
            .extra
            .pending_deletes
            .remove(&remote);
        chat.rooms[idx].selection.extra.pending_deletes.clear();
        if let Some(ids) = ids
            && found.is_none()
        {
            found = Some((idx, ids));
        }
    }
    found
}

fn removed_id(value: &Value) -> Option<String> {
    match value {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

/// Bridge 的 removeMessages 回执是 `{ ok, removedIds?, error? }`：
/// 只有显式 `ok: true` 才算成功，只按 `removedIds` 里确认删掉的 ID 动本地记录与镜像。
/// 没有在途请求时到达的回包（迟到/重复）不匹配任何房间，直接忽略。
fn handle_remove_response(chat: &mut Chat, uin: i64, event: &BridgeEvent, data: &Value) {
    let ack = data["ack"].as_array().and_then(|arr| arr.first());
    let ok = ack.and_then(|v| v.get("ok")).and_then(Value::as_bool) == Some(true);
    let error = ack
        .and_then(|v| v.get("error"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let confirmed: Vec<String> = ack
        .and_then(|v| v.get("removedIds"))
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |ids| ids.iter().filter_map(removed_id).collect());
    let Some(account) = response_account(chat, uin, event) else {
        return;
    };
    let Some((idx, requested)) = take_pending_deletes(chat, account) else {
        return;
    };
    if !ok {
        let reason = error.unwrap_or_else(|| "Bridge 未确认删除（回执缺少 ok）".into());
        chat.status = format!("删除消息失败：{reason}");
        return;
    }
    // 只认本次请求里的 ID：回执多报或错配到别批请求的 ID 一律不落地。
    let confirmed: Vec<String> = confirmed
        .into_iter()
        .filter(|id| requested.contains(id))
        .collect();
    if confirmed.is_empty() {
        chat.status = "删除回执没有确认任何消息，本地记录保持不变".into();
        return;
    }
    let before = chat.rooms[idx].messages.len();
    chat.rooms[idx]
        .messages
        .retain(|m| !confirmed.contains(&m.remote_id));
    let removed = before - chat.rooms[idx].messages.len();
    chat.rooms[idx].lookup.invalidate();
    // 本地历史镜像只移除 ACK.removedIds 确认的 ID；跨端广播 removeMessages 由 storage 镜像另行处理。
    crate::app::storage::on_removed(chat, uin, &confirmed);
    chat.status = format!("已删除 {removed} 条消息");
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

pub fn capture_rollback(room: &Room, message: &Message) -> VisibilityRollback {
    let remote = message.remote_id.as_str();
    let quotes = room
        .messages
        .iter()
        .filter(|other| other.id != message.id && other.quote_id.as_deref() == Some(remote))
        .map(|other| QuoteSnapshot {
            id: other.id,
            quote: other.quote.clone(),
            quote_author: other.quote_author.clone(),
            quote_id: other.quote_id.clone(),
        })
        .collect();
    VisibilityRollback {
        message: message.clone(),
        quotes,
        reply: room.reply.clone(),
    }
}

fn find_visibility_target(
    chat: &Chat,
    uin: i64,
    event: &BridgeEvent,
    data: &Value,
) -> Option<(usize, u64, String)> {
    let account = response_account(chat, uin, event)?;
    let id = data
        .as_str()
        .or_else(|| data.get("messageId")?.as_str())
        .filter(|id| !id.is_empty())?
        .to_owned();
    let scope = data.get("roomId").and_then(Value::as_i64);
    let mut found = None;
    for (index, room) in chat.rooms.iter().enumerate() {
        if room.account != account || scope.is_some_and(|remote| room.remote_id != remote) {
            continue;
        }
        let Some(message) = room.messages.iter().find(|message| message.remote_id == id) else {
            continue;
        };
        if found.is_some() {
            return None;
        }
        found = Some((index, message.id, id.clone()));
    }
    found
}

fn restore_rollback(chat: &mut Chat, index: usize, remote_id: &str, rollback: VisibilityRollback) {
    let account = chat.rooms[index].account;
    let remote_room = chat.rooms[index].remote_id;
    let mut recalled = false;
    let mut hidden = false;
    let mut recall_revealed = false;
    let mut recall_info = None;
    {
        let room = &mut chat.rooms[index];
        let local = rollback.message.id;
        if let Some(target) = room
            .messages
            .iter_mut()
            .find(|message| message.id == local && message.remote_id == remote_id)
        {
            *target = rollback.message;
            recalled = target.recalled;
            hidden = target.hidden;
            recall_revealed = target.recall_revealed;
            recall_info = target.recall_info.clone();
        }
        for snapshot in rollback.quotes {
            if let Some(message) = room
                .messages
                .iter_mut()
                .find(|message| message.id == snapshot.id)
            {
                message.quote = snapshot.quote;
                message.quote_author = snapshot.quote_author;
                message.quote_id = snapshot.quote_id;
            }
        }
        if room.reply.is_none() {
            room.reply = rollback.reply;
        }
        room.lookup.invalidate();
        crate::bridge::messages::sync_subtitle(room);
    }
    if let Some(bridge) = chat.bridge.as_mut() {
        if recalled && !recall_revealed {
            bridge.remember_local_redaction(
                account,
                remote_room,
                remote_id,
                "消息已撤回",
                recall_info,
            );
        } else if hidden {
            bridge.remember_local_redaction(account, remote_room, remote_id, "消息已隐藏", None);
        } else {
            bridge.forget_local_redaction(account, remote_room, remote_id);
        }
    }
    let mark = if recalled && !recall_revealed {
        "deleteMessage"
    } else if hidden {
        "hideMessage"
    } else {
        "revealMessage"
    };
    crate::app::storage::mark_local(chat, account, remote_id, mark);
}

fn visibility_success(
    chat: &mut Chat,
    uin: i64,
    event: &BridgeEvent,
    data: &Value,
    action: Action,
) {
    let Some((index, local, remote_id)) = find_visibility_target(chat, uin, event, data) else {
        return;
    };
    let Some(pending) = chat.rooms[index].selection.extra.pending.get(&remote_id) else {
        return;
    };
    if pending.action != action || pending.local != local {
        return;
    }
    if action == Action::Reveal && pending.needs_fetch {
        if pending.fetching {
            return;
        }
        start_reveal_fetch(chat, index, &remote_id);
        return;
    }
    chat.rooms[index].selection.extra.pending.remove(&remote_id);
    if !matches!(event.kind, Event::HideMessage(_) | Event::RevealMessage(_)) {
        chat.status = match action {
            Action::Hide => "已隐藏消息".into(),
            Action::Reveal => "已恢复显示".into(),
            _ => chat.status.clone(),
        };
    }
}

/// 为受保护隐藏的恢复发出定点拉取；失败时回滚到原隐藏占位并提示重试。
pub fn start_reveal_fetch(chat: &mut Chat, index: usize, remote_id: &str) -> bool {
    let Some(room) = chat.rooms.get(index) else {
        return false;
    };
    let Some(pending) = room.selection.extra.pending.get(remote_id) else {
        return false;
    };
    if !pending.needs_fetch || pending.fetching {
        return pending.fetching;
    }
    let account = room.account;
    let local_room_id = room.id;
    let remote_room = room.remote_id;
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    let request_id = NEXT_VISIBILITY_REQUEST.fetch_add(1, Ordering::Relaxed);
    let message_id = remote_id.to_owned();
    let sent = chat
        .dispatch(index, move |room_id| IcaCommand::SocketApiCallTracked {
            event: "fetchMessagesAround".into(),
            args: vec![json!(room_id), json!(message_id), json!(0), json!(0)],
            expect_ack: true,
            request_id,
        })
        .is_ok();
    if !sent {
        if let Some(pending) = chat.rooms[index].selection.extra.pending.remove(remote_id)
            && let Some(rollback) = pending.rollback
        {
            restore_rollback(chat, index, remote_id, *rollback);
        }
        chat.status = "恢复显示失败：无法获取原消息内容，请稍后重试".into();
        return false;
    }
    if let Some(pending) = chat.rooms[index].selection.extra.pending.get_mut(remote_id) {
        pending.fetching = true;
    }
    chat.rooms[index].selection.extra.fetches.insert(
        request_id,
        VisibilityFetch {
            local_room_id,
            remote_room,
            remote_message: remote_id.to_owned(),
            generation,
        },
    );
    chat.status = "正在获取原消息内容…".into();
    true
}

fn visibility_failure(
    chat: &mut Chat,
    uin: i64,
    event: &BridgeEvent,
    data: &Value,
    action: Action,
) {
    let Some((index, local, remote_id)) = find_visibility_target(chat, uin, event, data) else {
        return;
    };
    let Some(pending) = chat.rooms[index].selection.extra.pending.get(&remote_id) else {
        return;
    };
    if pending.action != action || pending.local != local {
        return;
    }
    let pending = chat.rooms[index]
        .selection
        .extra
        .pending
        .remove(&remote_id)
        .expect("刚刚确认存在的待确认操作");
    chat.rooms[index]
        .selection
        .extra
        .fetches
        .retain(|_, fetch| fetch.remote_message != remote_id);
    if let Some(rollback) = pending.rollback {
        restore_rollback(chat, index, &remote_id, *rollback);
    }
    let reason = data["message"]
        .as_str()
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .unwrap_or("请求发送失败");
    chat.status = match action {
        Action::Hide => format!("隐藏消息失败，已恢复原状：{reason}"),
        Action::Reveal => format!("恢复显示失败，已恢复原状：{reason}"),
        _ => chat.status.clone(),
    };
}

fn take_visibility_fetch(
    chat: &mut Chat,
    account: usize,
    request_id: u64,
) -> Option<(usize, VisibilityFetch)> {
    for index in 0..chat.rooms.len() {
        if chat.rooms[index].account != account {
            continue;
        }
        if let Some(fetch) = chat.rooms[index]
            .selection
            .extra
            .fetches
            .remove(&request_id)
        {
            return Some((index, fetch));
        }
    }
    None
}

fn finish_visibility_fetch_failure(
    chat: &mut Chat,
    index: usize,
    fetch: VisibilityFetch,
    reason: &str,
) {
    if let Some(pending) = chat.rooms[index]
        .selection
        .extra
        .pending
        .remove(&fetch.remote_message)
        && let Some(rollback) = pending.rollback
    {
        restore_rollback(chat, index, &fetch.remote_message, *rollback);
    }
    chat.status = format!("恢复显示失败：{reason}");
}

fn handle_visibility_fetch(chat: &mut Chat, uin: i64, event: &BridgeEvent, data: &Value) {
    let Some(account) = response_account(chat, uin, event) else {
        return;
    };
    let Some(request_id) = data["requestId"].as_u64() else {
        return;
    };
    let Some((index, fetch)) = take_visibility_fetch(chat, account, request_id) else {
        return;
    };
    if chat.rooms[index].id != fetch.local_room_id
        || chat.rooms[index].remote_id != fetch.remote_room
    {
        finish_visibility_fetch_failure(chat, index, fetch, "会话已变化，请重试");
        return;
    }
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    if generation != fetch.generation {
        finish_visibility_fetch_failure(chat, index, fetch, "连接已变化，请重试");
        return;
    }
    let raw_list = data["ack"].as_array().and_then(|arr| {
        if arr.len() == 1 && arr[0].is_array() {
            arr[0].as_array()
        } else {
            Some(arr)
        }
    });
    let mine = chat.account_uid(account);
    let mut restored = false;
    if let Some(items) = raw_list {
        for item in items {
            let Ok(wire) = WireMessage::deserialize(item) else {
                continue;
            };
            if wire.msg_id != fetch.remote_message {
                continue;
            }
            if let Some(room) = chat.rooms.get_mut(index) {
                restored |=
                    crate::bridge::messages::restore_from_wire(room, wire, mine, fetch.remote_room);
            }
        }
    }
    if restored {
        chat.rooms[index]
            .selection
            .extra
            .pending
            .remove(&fetch.remote_message);
        chat.status = "已恢复显示".into();
    } else {
        finish_visibility_fetch_failure(chat, index, fetch, "未能获取原消息内容，请稍后重试");
    }
}

fn handle_visibility_fetch_failed(chat: &mut Chat, uin: i64, event: &BridgeEvent, data: &Value) {
    let Some(account) = response_account(chat, uin, event) else {
        return;
    };
    let Some(request_id) = data["requestId"].as_u64() else {
        return;
    };
    let Some((index, fetch)) = take_visibility_fetch(chat, account, request_id) else {
        return;
    };
    let reason = data["message"]
        .as_str()
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .unwrap_or("未能获取原消息内容，请稍后重试");
    finish_visibility_fetch_failure(chat, index, fetch, reason);
}
