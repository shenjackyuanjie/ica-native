//! 历史分页、撤回与复读、已读同步与服务端失败回执。

use crate::bridge::events::EventEffect;
use crate::bridge::patch::RenewalPatch;
use crate::bridge::{Session, messages};
use crate::ica::BridgeEventKind as Event;
use crate::ica::types::message::{Message as WireMessage, message_id, parse_recall_info};
use crate::model::{Redaction, Room, Visibility};
use serde::Deserialize;
use serde_json::Value;

pub fn apply_history(
    session: &mut Session,
    kind: &Event,
    data: &Value,
    rooms: &mut [Room],
    next_message: &mut u64,
    media_changed: &mut bool,
    mut notice: impl FnMut(&str),
) -> EventEffect {
    let Some(remote) = data["roomId"].as_i64() else {
        return EventEffect::Ignore;
    };
    let Some((state, room)) = session.find(data, rooms) else {
        return EventEffect::Ignore;
    };
    if matches!(kind, Event::AppendOlderMessages(_)) && state.request.is_none() {
        return EventEffect::Ignore;
    }
    if matches!(kind, Event::AppendOlderMessages(_)) {
        state.request = None;
    }
    room.loading = state.request.is_some();
    let Ok(page) = Vec::<WireMessage>::deserialize(&data["messages"]) else {
        notice("历史消息格式无效，请重新加载");
        return EventEffect::Ignore;
    };
    state.snapshot = true;
    let before = room.messages.len();
    // 同一页中的引用也要服从该页后面才出现的撤回标记。
    let mut changed = false;
    for msg in &page {
        changed |= session.redactions.record(remote, msg);
    }
    if changed {
        *media_changed |= session.redactions.apply(remote, room);
    }
    messages::merge(
        room,
        page,
        session.user,
        next_message,
        remote,
        &session.redactions,
    );
    room.has_older = if matches!(kind, Event::SetMessages(_)) {
        !room.messages.is_empty()
    } else {
        room.messages.len() > before
    };
    EventEffect::Continue
}

pub fn invalidate_summary(room: &mut Room) {
    room.mirror.drop_summary();
    room.snapshot = None;
    room.snapshot_floor_ms = room.snapshot_floor_ms.max(room.activity_ms);
    room.subtitle = if room.group { "群聊" } else { "好友" }.into();
}

pub fn apply_redaction(
    session: &mut Session,
    account: usize,
    kind: &Event,
    data: &Value,
    rooms: &mut [Room],
    media_changed: &mut bool,
) -> EventEffect {
    let Some(key) = message_id(data.get("messageId").unwrap_or(data)) else {
        return EventEffect::Ignore;
    };
    let id = key.as_str();
    let scope = data.get("roomId").and_then(Value::as_i64);
    if data.is_object() && scope.is_none() {
        return EventEffect::Ignore;
    }
    let reason = if matches!(kind, Event::DeleteMessage(_)) {
        Redaction::Recalled
    } else {
        Redaction::Hidden
    };
    let recall = if reason == Redaction::Recalled {
        parse_recall_info(data.get("recallInfo").or_else(|| data.get("recall_info")))
    } else {
        None
    };
    session
        .redactions
        .remember_recall(scope, id, reason, recall);
    let snapshot_room = scope.or_else(|| messages::legacy_room(id)).or_else(|| {
        rooms
            .iter()
            .find(|r| r.account == account && r.messages.iter().any(|m| m.remote_id == id))
            .map(|r| r.remote_id)
    });
    for room in rooms
        .iter_mut()
        .filter(|r| r.account == account && scope.is_none_or(|target| r.remote_id == target))
    {
        // 字符串撤回没有房间号。不能定位时保守清除该账号未核实的摘要，
        // 同一活跃时间的列表重放也不能恢复已撤回的原文。
        if snapshot_room.is_none_or(|remote| remote == room.remote_id)
            && (room.snapshot.is_some() || (scope.is_some() && room.messages.is_empty()))
        {
            invalidate_summary(room);
        }
        *media_changed |= session.redactions.apply(room.remote_id, room);
    }
    EventEffect::Continue
}

pub fn apply_reveal(
    session: &mut Session,
    account: usize,
    data: &Value,
    rooms: &mut [Room],
) -> EventEffect {
    let Some(key) = message_id(data.get("messageId").unwrap_or(data)) else {
        return EventEffect::Ignore;
    };
    let id = key.as_str();
    let scope = data.get("roomId").and_then(Value::as_i64);
    if data.is_object() && scope.is_none() {
        return EventEffect::Ignore;
    }
    session
        .redactions
        .update(scope, id, Visibility::default(), Some(true), None);
    for room in rooms
        .iter_mut()
        .filter(|r| r.account == account && scope.is_none_or(|target| r.remote_id == target))
    {
        if session.redactions.removed(room.remote_id, id) {
            continue;
        }
        if let Some(index) = room.messages.iter().position(|m| m.remote_id == id) {
            let message = &mut room.messages[index];
            if !message.hidden {
                message.set_visibility(Visibility {
                    reveal: true,
                    ..message.visibility
                });
                messages::revised(room, index);
            }
            room.mirror.changed();
        }
    }
    EventEffect::Continue
}

pub fn apply_renewal(
    session: &mut Session,
    renewal: Option<&RenewalPatch>,
    rooms: &mut [Room],
    media_changed: &mut bool,
) -> EventEffect {
    let Some(renewal) = renewal else {
        return EventEffect::Ignore;
    };
    let Some(remote) = renewal.room_id else {
        return EventEffect::Ignore;
    };
    let id = &renewal.message_id;
    let patch = &renewal.patch;
    let changed = session.redactions.update(
        Some(remote),
        id,
        patch.visibility(),
        patch
            .reveal
            .or_else(|| patch.redaction_reason().map(|_| false)),
        patch.recall_info.clone(),
    );
    let Some(local) = session.rooms.get(&remote).map(|s| s.local_id) else {
        return EventEffect::Continue;
    };
    let Some(room) = rooms.iter_mut().find(|r| r.id == local) else {
        return EventEffect::Continue;
    };
    if session.redactions.reason(remote, id).is_some()
        && (room.snapshot.is_some() || room.messages.is_empty())
    {
        invalidate_summary(room);
    }
    if changed {
        *media_changed |= session.redactions.apply(remote, room);
    }
    let Some(index) = room.messages.iter().position(|m| m.remote_id == *id) else {
        return EventEffect::Continue;
    };
    let message = &mut room.messages[index];
    if message.hidden
        && patch.reveal == Some(true)
        && (patch.content.is_some() || patch.files.is_some())
    {
        message.set_visibility(Visibility {
            reveal: true,
            ..message.visibility
        });
    }
    if message.protocol_system || message.hidden || message.visibility.flash {
        return EventEffect::Continue;
    }
    if let Some(content) = &patch.content {
        message.set_content(content.clone());
        message.forward = None;
    }
    if let Some(files) = &patch.files {
        messages::apply_files(message, files.clone());
        *media_changed = true;
    }
    if patch.reply_present {
        messages::apply_quote(message, patch.reply.clone(), remote, &session.redactions);
    }
    if let Some(code) = patch.get("code") {
        message.code = (!code.is_null()).then(|| code.clone());
    }
    messages::apply_extras(message, &patch.fields);
    if let Some(title) = patch.get("title").and_then(Value::as_str) {
        message.title = title.to_owned();
    }
    if let Some(wire) = message.wire.as_mut() {
        let value = std::sync::Arc::make_mut(wire);
        if let Some(object) = value.as_object_mut() {
            for (key, field) in &patch.fields {
                object.insert(key.clone(), field.clone());
            }
        }
    }
    messages::revised(room, index);
    EventEffect::Continue
}

pub fn apply_sync_read(session: &Session, data: &Value, rooms: &mut [Room]) -> EventEffect {
    if let Some(c) = data.as_i64().and_then(|id| session.rooms.get(&id))
        && let Some(room) = rooms.iter_mut().find(|r| r.id == c.local_id)
    {
        room.read_through_ms = room.read_through_ms.max(room.activity_ms);
        room.unread_request = None;
        room.manual_unread = false;
        room.unread = 0;
        room.at_me = false;
        room.at_all = false;
        room.mirror.read();
    }
    EventEffect::Continue
}

pub fn apply_command_failed(
    session: &mut Session,
    data: &Value,
    rooms: &mut [Room],
    mut notice: impl FnMut(&str),
) -> EventEffect {
    let Some((state, room)) = session.find(data, rooms) else {
        return EventEffect::RouteOnly;
    };
    match data["kind"].as_str() {
        Some("olderTimeout") if state.request != data["request"].as_u64() => {}
        Some("fetchMessages" | "olderTimeout") => {
            state.request = None;
            room.loading = false;
            notice("加载失败，请重试");
        }
        Some("sendMessage" | "sendImageMessage" | "sendMultiImageMessage") => {
            notice(state.pending.failed(room));
        }
        // 文件事件不参与文本/图片的无流水号回退，更不自动重新提交附件。
        Some("sendFileMessage") => notice(if data["status"] == "submissionUnknown" {
            "文件消息提交结果不明，请先核实聊天记录"
        } else {
            "文件未提交，请检查连接和本地附件后重试"
        }),
        // 手打的同形标记文本走 raw 文本链发送，同样要结算待核副本并回滚草稿。
        Some("sendRawMessage") if state.pending.has_raw_marker() => {
            notice(state.pending.failed(room));
        }
        _ => {}
    }
    EventEffect::Continue
}
