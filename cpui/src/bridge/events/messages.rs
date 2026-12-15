//! 历史分页、撤回与复读、已读同步与服务端失败回执。

use crate::bridge::events::EventEffect;
use crate::bridge::patch::RenewalPatch;
use crate::bridge::{Session, messages};
use crate::ica::BridgeEventKind as Event;
use crate::ica::types::files::MessageFile;
use crate::ica::types::message::{Message as WireMessage, parse_recall_info};
use crate::model::{MAX_IMAGES, MAX_TOTAL_BYTES, Message, Room};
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
    if let Some(raw_list) = data["messages"].as_array() {
        messages::apply_extras(room, raw_list);
    }
    room.has_older = if matches!(kind, Event::SetMessages(_)) {
        !room.messages.is_empty()
    } else {
        room.messages.len() > before
    };
    EventEffect::Continue
}

pub fn apply_redaction(
    session: &mut Session,
    account: usize,
    kind: &Event,
    data: &Value,
    rooms: &mut [Room],
    media_changed: &mut bool,
) -> EventEffect {
    let Some(id) = data.as_str().or_else(|| data.get("messageId")?.as_str()) else {
        return EventEffect::Ignore;
    };
    let scope = data.get("roomId").and_then(Value::as_i64);
    if data.is_object() && scope.is_none() {
        return EventEffect::Ignore;
    }
    let reason = if matches!(kind, Event::DeleteMessage(_)) {
        "消息已撤回"
    } else {
        "消息已隐藏"
    };
    let recall = if reason == "消息已撤回" {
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
            room.mirror.drop_summary();
            room.snapshot = None;
            room.snapshot_floor_ms = room.snapshot_floor_ms.max(room.activity_ms);
            room.subtitle = if room.group { "群聊" } else { "好友" }.into();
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
    let Some(id) = data.as_str().or_else(|| data.get("messageId")?.as_str()) else {
        return EventEffect::Ignore;
    };
    let scope = data.get("roomId").and_then(Value::as_i64);
    if data.is_object() && scope.is_none() {
        return EventEffect::Ignore;
    }
    for room in rooms
        .iter_mut()
        .filter(|r| r.account == account && scope.is_none_or(|target| r.remote_id == target))
    {
        session.redactions.forget(room.remote_id, id);
        for message in &mut room.messages {
            if message.remote_id != id {
                continue;
            }
            if message.recalled {
                message.show_recalled();
            }
            message.hidden = false;
            room.mirror.changed();
        }
        room.lookup.invalidate();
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
    let Some((_, room)) = session.find(&serde_json::json!({ "roomId": remote }), rooms) else {
        return EventEffect::Ignore;
    };
    let id = &renewal.message_id;
    let patch = &renewal.patch;
    if let Some(reason) = patch.redaction_reason() {
        let recall = if reason == "消息已撤回" {
            patch.recall_info.clone()
        } else {
            None
        };
        session
            .redactions
            .remember_recall(Some(remote), id, reason, recall);
        *media_changed |= session.redactions.apply(remote, room);
        return EventEffect::Continue;
    }
    if patch.reveal == Some(true) && patch.deleted != Some(true) && patch.hide != Some(true) {
        session.redactions.forget(remote, id);
    }
    let Some(index) = room
        .messages
        .iter()
        .position(|m| !m.system && m.remote_id == *id)
    else {
        return EventEffect::Continue;
    };
    let message = &mut room.messages[index];
    if let Some(content) = &patch.content {
        message.text.clone_from(content);
        message.forward = None;
    }
    let mut attachments_changed = false;
    if let Some(files) = &patch.files {
        apply_patch_files(message, files);
        attachments_changed = true;
    }
    if patch.reply_present {
        if let Some(reply) = &patch.reply {
            if session.redactions.reason(remote, &reply.msg_id).is_none() {
                let body = if reply.content.trim().is_empty()
                    && (reply.file.is_some() || !reply.files.is_empty())
                {
                    "[图片或附件]"
                } else {
                    &reply.content
                };
                message.quote_id = Some(reply.msg_id.clone());
                message.quote = Some(format!("{}：{}", reply.sender_name, body));
                message.quote_author = Some(reply.sender_name.clone());
            } else {
                message.quote = None;
                message.quote_author = None;
                message.quote_id = None;
            }
        } else {
            message.quote = None;
            message.quote_author = None;
            message.quote_id = None;
        }
    }
    if let Some(code) = patch.get("code") {
        message.code = (!code.is_null()).then(|| code.clone());
    }
    if let Some(markdown) = patch.get("markdown").and_then(Value::as_bool) {
        message.markdown = markdown;
    }
    if patch.contains("button_rows") {
        message.button_rows = messages::parse_button_rows(patch.get("button_rows"));
    }
    if patch.contains("emoji_reactions") {
        message.reactions = messages::parse_reactions(patch.get("emoji_reactions"));
    }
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
    *media_changed |= attachments_changed;
    messages::revised(room, index);
    EventEffect::Continue
}

fn apply_patch_files(message: &mut Message, files: &[MessageFile]) {
    let mut remaining = MAX_TOTAL_BYTES;
    let mut images = Vec::new();
    let mut downloads = Vec::new();
    let mut reply_files = Vec::new();
    let mut names = Vec::new();
    let mut omitted = 0usize;
    for file in files {
        let mut file = file.clone();
        let kind = file.file_type.to_ascii_lowercase();
        if kind == "image" || kind.starts_with("image/") {
            if images.len() >= MAX_IMAGES {
                omitted += 1;
                continue;
            }
            let mut pic = messages::picture(&file.url, &mut remaining);
            pic.gif = kind == "image/gif"
                || file
                    .name
                    .as_deref()
                    .is_some_and(|name| name.to_ascii_lowercase().ends_with(".gif"));
            images.push(pic);
        } else if downloads.len() < MAX_IMAGES {
            downloads.push(file.clone());
            names.push(file.name.clone().unwrap_or_else(|| "附件".into()));
        } else {
            omitted += 1;
            continue;
        }
        file.url = String::new();
        reply_files.push(file);
    }
    if omitted > 0 {
        names.push(format!("另有 {omitted} 个附件未展示"));
    }
    message.images = images;
    message.downloads = downloads;
    message.reply_files = reply_files;
    message.file = (!names.is_empty()).then(|| names.join("、"));
}

pub fn apply_sync_read(session: &Session, data: &Value, rooms: &mut [Room]) -> EventEffect {
    if let Some(c) = data.as_i64().and_then(|id| session.rooms.get(&id))
        && let Some(room) = rooms.iter_mut().find(|r| r.id == c.local_id)
    {
        room.read_through_ms = room.read_through_ms.max(room.activity_ms);
        room.unread = usize::from(room.manual_unread);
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
        // 手打的同形标记文本走 raw 文本链发送，同样要结算待核副本并回滚草稿。
        Some("sendRawMessage") if state.pending.has_raw_marker() => {
            notice(state.pending.failed(room));
        }
        _ => {}
    }
    EventEffect::Continue
}
