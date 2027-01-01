//! 在来源会话重发完整消息：优先原始消息链；缺链时按卡片、图片或正文还原。

use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use cpui::Ui;
use serde_json::{Value, json};

use crate::{
    app::demo::images,
    bridge::{Bridge, messages::reply_payload},
    chat::message_ops::dialogs::{checked_image, checked_nonmedia, checked_voice},
    ica::{
        IcaCommand,
        types::{files::MessageFile, message::ReplyMessage},
    },
    media::{self, Quality, Request, Stamp},
    model::{Chat, Message, Picture, Room},
};

pub fn plus_one(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64) {
    if chat.rooms[index].selection.repeat_batch.is_some() {
        ui.toast("当前会话正在批量 +1").warning();
        return;
    }
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system && !m.hidden && !m.visibility.deleted)
        .cloned()
    else {
        return;
    };
    match submit(chat, index, msg) {
        Ok(true) => {
            ui.toast(if chat.is_demo() {
                "已在本地 +1"
            } else {
                "已提交 +1"
            });
        }
        Ok(false) => {
            ui.toast("原图加载完成后将 +1");
            ui.request_repaint();
        }
        Err(reason) => {
            ui.toast(reason).warning();
        }
    }
}

pub fn submit(chat: &mut Chat, index: usize, mut msg: Message) -> Result<bool, &'static str> {
    if chat.is_read_only() {
        return Err("只读历史库不能发送消息");
    }
    let online = chat.bridge.is_some();
    if let Some(bridge) = &chat.bridge
        && let Some(mut chain) = raw_chain(&msg).or_else(|| card_chain(&msg))
        && chain.iter().any(|item| item["type"] != "reply")
    {
        preserve_raw_reply(bridge, &chat.rooms[index], &msg, &mut chain);
        chat.dispatch(index, |room_id| IcaCommand::SendRawMessage {
            room_id,
            content: Value::Array(chain),
        })?;
        return Ok(true);
    }
    let demo_images = chat.is_demo() && msg.images.iter().all(images::Sample::repeat);
    if (online || demo_images) && supports_images(&msg) {
        return start(chat, index, &msg);
    }
    if online {
        // 摘要不能冒充卡片、文件、视频或语音；闪照缺链也不能按普通图重发。
        if msg.visibility.flash
            || !msg.images.is_empty()
            || msg.file.is_some()
            || !msg.downloads.is_empty()
            || msg.code.is_some()
            || msg.forward.is_some()
            || msg.raw_msg.as_ref().is_some_and(|raw| {
                let items = raw_items(raw);
                items.is_empty() || items.iter().any(|item| item["type"] != "reply")
            })
        {
            return Err("缺少可重发的原始内容，未发送 +1");
        }
        msg.mentions.clear();
        let room = &chat.rooms[index];
        send_repeat(chat.bridge.as_mut().unwrap(), room, &msg)?;
    } else {
        msg.id = 0;
        msg.remote_id.clear();
        local_send(chat, index, msg)?;
    }
    Ok(true)
}

fn quote_id(msg: &Message) -> Option<&str> {
    msg.quote_id.as_deref().filter(|id| !id.trim().is_empty())
}

fn raw_reply_id(item: &Value) -> Option<&Value> {
    (item["type"] == "reply").then(|| {
        let data = item.get("data").unwrap_or(item);
        &data["id"]
    })
}

fn raw_items(raw: &Value) -> &[Value] {
    raw.as_array()
        .map_or(std::slice::from_ref(raw), Vec::as_slice)
}

fn id_text(value: &Value) -> Option<Cow<'_, str>> {
    if let Some(text) = value.as_str().filter(|id| !id.trim().is_empty()) {
        Some(Cow::Borrowed(text))
    } else {
        value
            .as_number()
            .map(|number| Cow::Owned(number.to_string()))
    }
}

fn legacy_reply_id(msg: &Message) -> Option<&Value> {
    // 有结构化引用却没显示 ID，可能已被隐藏或撤回，不能另从原始链挑一个。
    if msg
        .wire
        .as_ref()
        .is_some_and(|wire| !wire["replyMessage"].is_null())
    {
        return None;
    }
    let mut replies = raw_items(msg.raw_msg.as_ref()?)
        .iter()
        .filter_map(raw_reply_id);
    let id = replies.next()?;
    replies.next().is_none().then_some(id)
}

fn repeat_quote(msg: &Message) -> Option<Cow<'_, str>> {
    quote_id(msg)
        .map(Cow::Borrowed)
        .or_else(|| legacy_reply_id(msg).and_then(id_text))
}

fn can_quote(bridge: &Bridge, room: &Room, id: &str) -> bool {
    !bridge.redacted(room.account, room.remote_id, id)
        && !room
            .messages
            .iter()
            .any(|msg| msg.remote_id == id && (msg.system || msg.hidden || msg.visibility.deleted))
}

fn preserve_raw_reply(bridge: &Bridge, room: &Room, msg: &Message, chain: &mut Vec<Value>) {
    // 如果原始链已经有回复，保留正确的引用及其 ID 类型；回退卡片或缺段的链则补上。
    chain.retain(|item| item["type"] != "reply");
    if let Some(target) = repeat_quote(msg).filter(|id| can_quote(bridge, room, id)) {
        let wire_id = msg.raw_msg.as_ref().and_then(|raw| {
            raw_items(raw)
                .iter()
                .filter_map(raw_reply_id)
                .find(|id| id_text(id).as_deref() == Some(target.as_ref()))
        });
        let id = wire_id
            .cloned()
            .unwrap_or_else(|| Value::String(target.into_owned()));
        chain.insert(0, json!({"type":"reply", "data":{"id":id}}));
    }
}

fn send_repeat(bridge: &mut Bridge, room: &Room, msg: &Message) -> Result<(), &'static str> {
    let reply = repeat_quote(msg)
        .filter(|id| can_quote(bridge, room, id))
        .map(|id| {
            if let Some(original) = room
                .messages
                .iter()
                .find(|row| row.remote_id == id.as_ref())
            {
                return (original.id, reply_payload(original));
            }
            // 引用对象没出现在当前页也能回复：用服务端给出的 ID 和安全的显示摘要。
            let author = msg.quote_author.as_deref().unwrap_or_default();
            let summary = msg.quote.as_deref().unwrap_or_default();
            let content = summary
                .strip_prefix(&format!("{author}："))
                .unwrap_or(summary);
            (
                0,
                ReplyMessage {
                    msg_id: id.into_owned(),
                    content: content.into(),
                    sender_name: author.into(),
                    file: None,
                    files: vec![],
                },
            )
        });
    bridge.send_repeat(room, msg, reply)
}

fn raw_chain(msg: &Message) -> Option<Vec<Value>> {
    let raw = msg.raw_msg.as_ref()?;
    let items = match raw {
        Value::Array(items) if !items.is_empty() => items.as_slice(),
        Value::Object(_) => std::slice::from_ref(raw),
        _ => return None,
    };
    let kinds: Vec<_> = items
        .iter()
        .map(|item| {
            item.get("type")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .collect::<Option<_>>()?;
    let count = |kind| kinds.iter().filter(|&&item| item == kind).count();
    // 回复段不等于正文：只剩图片和回复的图文仍需按原图与正文整条还原。
    if !msg.text.trim().is_empty()
        && kinds.iter().all(|kind| matches!(*kind, "image" | "reply"))
        && supports_images(msg)
    {
        return None;
    }
    if count("image") < msg.images.len()
        || (msg.code.is_some() || msg.forward.is_some())
            && !["json", "xml", "forward"]
                .iter()
                .any(|kind| kinds.contains(kind))
    {
        return None;
    }
    // 有下载附件时只复用包含对应消息段的链，不把只剩正文或占位的链当成完整原消息。
    for (mime, kind) in [("audio/", "record"), ("video/", "video"), ("", "file")] {
        let needed = msg
            .downloads
            .iter()
            .filter(|file| {
                if mime.is_empty() {
                    !file.file_type.starts_with("audio/") && !file.file_type.starts_with("video/")
                } else {
                    file.file_type.starts_with(mime)
                }
            })
            .count();
        if count(kind) < needed {
            return None;
        }
    }
    let mut pictures = msg.images.iter();
    items
        .iter()
        .zip(kinds)
        .map(|(item, kind)| {
            let data = item.get("data").unwrap_or(item);
            match kind {
                "image" => checked_image(
                    &[data["url"].as_str(), data["file"].as_str()],
                    pictures.next(),
                ),
                "record" => checked_voice(&[data["file"].as_str(), data["url"].as_str()]),
                "at" => {
                    let qq = &data["qq"];
                    (qq.is_number() || qq.is_string())
                        .then(|| json!({"type":"at", "data":{"qq":qq}}))
                }
                // 回复是元数据，统一在 preserve_raw_reply 重新校验并生成。
                "reply" => Some(json!({"type":"reply"})),
                _ => checked_nonmedia(kind, data),
            }
        })
        .collect::<Option<Vec<_>>>()
}

fn card_chain(msg: &Message) -> Option<Vec<Value>> {
    if msg.visibility.flash
        || !msg.images.is_empty()
        || msg.file.is_some()
        || !msg.downloads.is_empty()
    {
        return None;
    }
    let code = msg.code.as_ref()?;
    let (kind, source) = match code {
        Value::Object(_) | Value::Array(_) => ("json", code.to_string()),
        Value::String(source)
            if serde_json::from_str::<Value>(source)
                .is_ok_and(|v| v.is_object() || v.is_array()) =>
        {
            ("json", source.clone())
        }
        Value::String(source) if roxmltree::Document::parse(source).is_ok() => {
            ("xml", source.clone())
        }
        _ => return None,
    };
    Some(vec![json!({"type": kind, "data": {"data": source}})])
}

fn local_send(chat: &mut Chat, index: usize, msg: Message) -> Result<(), &'static str> {
    let reply = chat.rooms[index].reply.take();
    let sent = chat.send_at(index, msg);
    chat.rooms[index].reply = reply;
    sent.then_some(()).ok_or("演示消息未发送")
}

enum Source {
    Remote(Stamp),
    Local(Weak<[u8]>),
}

struct Slot {
    source: Source,
    requested: bool,
}

pub struct Pending {
    message: u64,
    content_version: u64,
    remote_id: String,
    text: String,
    files: Vec<MessageFile>,
    slots: Vec<Slot>,
}

pub struct Batch {
    ids: VecDeque<(u64, u64)>,
    sent: usize,
    skipped: usize,
    next: Instant,
    window: cpui::Window,
}

const BATCH_INTERVAL: Duration = Duration::from_millis(500);

pub fn can_batch(msg: &Message) -> bool {
    super::Selection::selectable(msg)
        && !msg.markdown
        && msg.file.is_none()
        && msg
            .downloads
            .iter()
            .all(|file| file.is_image() || file.file_type.starts_with("audio/"))
}

pub fn begin_batch(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, ids: Vec<u64>) {
    if chat.is_read_only() || chat.rooms[index].selection.repeating_batch() || ids.is_empty() {
        return;
    }
    let room = &mut chat.rooms[index];
    let ids = ids
        .into_iter()
        .filter_map(|id| {
            room.messages
                .iter()
                .find(|message| message.id == id)
                .map(|message| (id, message.content_version))
        })
        .collect();
    let selection = &mut room.selection;
    selection.repeat_batch = Some(Batch {
        ids,
        sent: 0,
        skipped: 0,
        next: Instant::now(),
        window: ui.window(),
    });
    selection.ids.clear();
    ui.toast("正在批量 +1…");
    ui.request_repaint();
}

pub fn show_batch(ui: &mut Ui<'_>, chat: &mut Chat) {
    let now = Instant::now();
    let mut next = None;
    for room in &mut chat.rooms {
        if let Some((window, sent, skipped)) = room.selection.repeat_notice
            && window == ui.window()
        {
            room.selection.repeat_notice = None;
            let message = format!("批量 +1：已提交 {sent} 条，{skipped} 条未发送");
            if skipped == 0 {
                ui.toast(message).success();
            } else {
                ui.toast(message).warning();
            }
        }
        if room.selection.repeat_picture.is_none()
            && let Some(batch) = &room.selection.repeat_batch
        {
            let delay = batch.next.saturating_duration_since(now);
            next = Some(next.map_or(delay, |current: Duration| current.min(delay)));
        }
    }
    if let Some(delay) = next {
        ui.request_repaint_after(delay);
    }
}

fn supports_images(msg: &Message) -> bool {
    !msg.images.is_empty()
        && !msg.visibility.flash
        && !msg.visibility.deleted
        && msg.file.is_none()
        && msg.downloads.is_empty()
        && msg.code.is_none()
        && msg.forward.is_none()
        && msg.reply_files.iter().all(MessageFile::is_image)
}

fn start(chat: &mut Chat, index: usize, msg: &Message) -> Result<bool, &'static str> {
    let room = &mut chat.rooms[index];
    if room.selection.repeat_picture.is_some() {
        return Err("当前会话已有一条图片 +1 在等待原图");
    }
    let slots = msg
        .images
        .iter()
        .map(|pic| {
            // 不尝试加载外链；用户手动显示过的第三方图也不走自动重发。
            if pic.external.is_some() {
                return Err("此图片来源不支持 +1");
            }
            let source = if let Some(remote) = &pic.remote {
                Source::Remote(remote.stamp())
            } else if let Some(bytes) = &pic.bytes {
                Source::Local(Arc::downgrade(bytes))
            } else {
                return Err("原图不可用，未发送 +1");
            };
            Ok(Slot {
                source,
                requested: false,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let pending = Pending {
        message: msg.id,
        content_version: msg.content_version,
        remote_id: msg.remote_id.clone(),
        text: msg.text.clone(),
        files: msg.reply_files.clone(),
        slots,
    };
    advance_at(chat, index, pending)
}

fn advance(
    room: &mut Room,
    mut pending: Pending,
    download_limit: u64,
    mut load: impl FnMut(&mut Room, Request) -> Result<(), &'static str>,
) -> Result<Option<Message>, &'static str> {
    let msg = room
        .messages
        .iter()
        .find(|msg| {
            msg.id == pending.message
                && msg.content_version == pending.content_version
                && msg.remote_id == pending.remote_id
                && !msg.hidden
                && !msg.system
                && supports_images(msg)
                && msg.text == pending.text
                && msg.reply_files == pending.files
                && msg.images.len() == pending.slots.len()
        })
        .ok_or("原消息已变更")?;
    let mut images = Vec::with_capacity(pending.slots.len());
    let mut missing = Vec::new();
    for (index, (pic, slot)) in msg.images.iter().zip(&pending.slots).enumerate() {
        let same = match &slot.source {
            Source::Remote(stamp) => pic
                .remote
                .as_ref()
                .is_some_and(|remote| stamp.matches(remote)),
            Source::Local(source) => pic
                .bytes
                .as_ref()
                .is_some_and(|bytes| source.ptr_eq(&Arc::downgrade(bytes))),
        };
        if !same || pic.external.is_some() {
            return Err("原图片已变更");
        }
        if let Some(bytes) = &pic.bytes {
            if pic.remote.is_some() && bytes.len() as u64 > download_limit {
                return Err(media::REPEAT_DOWNLOAD_LIMIT);
            }
            if bytes.len() > crate::ica::types::message::MAX_IMAGE_PAYLOAD_BYTES {
                return Err(media::REPEAT_SEND_LIMIT);
            }
            images.push(Picture {
                bytes: Some(bytes.clone()),
                sticker: pic.sticker,
                gif: pic.gif,
                ..Default::default()
            });
        } else if !pic.loading {
            if let Some(reason) = pic
                .image_limit
                .and_then(|failure| failure.repeat_rejection(download_limit))
            {
                return Err(reason);
            }
            if slot.requested {
                return Err(pic.error.unwrap_or("原图不可用"));
            }
            missing.push(index);
        }
    }
    if images.len() == pending.slots.len() {
        return Ok(Some(Message {
            text: pending.text,
            reply_files: pending.files,
            images,
            quote_id: repeat_quote(msg).map(Cow::into_owned),
            quote: msg.quote.clone(),
            quote_author: msg.quote_author.clone(),
            ..Default::default()
        }));
    }
    for index in missing {
        match load(
            room,
            Request {
                message: pending.message,
                index,
                quality: Quality::Original,
            },
        ) {
            Ok(()) => pending.slots[index].requested = true,
            Err(media::BUSY) => break,
            Err(error) => return Err(error),
        }
    }
    room.selection.repeat_picture = Some(pending);
    Ok(None)
}

fn advance_at(chat: &mut Chat, index: usize, pending: Pending) -> Result<bool, &'static str> {
    let demo = chat.is_demo();
    let limit = chat
        .preferences
        .committed_reading()
        .chat_image_limit_bytes();
    let room = &mut chat.rooms[index];
    if let Some(bridge) = &mut chat.bridge {
        let msg = advance(room, pending, limit, |room, request| {
            bridge.load_repeat_picture(room, request, limit)
        })?;
        if let Some(msg) = msg {
            send_repeat(bridge, room, &msg)?;
            return Ok(true);
        }
    } else if demo {
        let msg = advance(room, pending, limit, |room, request| {
            images::load(room, request, limit).ok_or("演示原图不可用")?;
            Ok(())
        })?;
        if let Some(msg) = msg {
            local_send(chat, index, msg)?;
            return Ok(true);
        }
    } else {
        return Err("账号未连接");
    }
    Ok(false)
}

pub fn poll(chat: &mut Chat) {
    if chat.bridge.is_none() && !chat.is_demo() {
        return;
    }
    for index in 0..chat.rooms.len() {
        if chat.rooms[index].selection.repeat_batch.is_some() {
            poll_batch(chat, index);
            continue;
        }
        let Some(pending) = chat.rooms[index].selection.repeat_picture.take() else {
            continue;
        };
        match advance_at(chat, index, pending) {
            Ok(false) => {}
            Ok(true) if chat.is_demo() => chat.status = "演示：原图已齐，已在本地 +1".into(),
            Ok(true) => chat.status = "已提交图片 +1".into(),
            Err(error) => chat.status = format!("图片 +1 未发送：{error}"),
        }
    }
}

fn poll_batch(chat: &mut Chat, index: usize) {
    let Some(mut batch) = chat.rooms[index].selection.repeat_batch.take() else {
        return;
    };
    let now = Instant::now();
    let result = if let Some(pending) = chat.rooms[index].selection.repeat_picture.take() {
        Some(advance_at(chat, index, pending))
    } else if batch.next <= now {
        batch.ids.pop_front().map(|(id, version)| {
            let message = chat.rooms[index]
                .messages
                .iter()
                .find(|msg| msg.id == id && msg.content_version == version && can_batch(msg))
                .cloned();
            message
                .ok_or("消息已失效或不支持批量 +1")
                .and_then(|msg| submit(chat, index, msg))
        })
    } else {
        None
    };
    match result {
        Some(Ok(true)) => {
            batch.sent += 1;
            batch.next = now + BATCH_INTERVAL;
        }
        Some(Err(_)) => {
            batch.skipped += 1;
            batch.next = now + BATCH_INTERVAL;
        }
        Some(Ok(false)) | None => {}
    }
    let selection = &mut chat.rooms[index].selection;
    if batch.ids.is_empty() && selection.repeat_picture.is_none() {
        selection.repeat_notice = Some((batch.window, batch.sent, batch.skipped));
    } else {
        selection.repeat_batch = Some(batch);
    }
}
