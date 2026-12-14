//! 协议消息与视图消息之间的单向转换。保留原始字符串 ID 做分页、去重、引用。

use crate::ica::IcaCommand;
use crate::ica::types::message::{
    At, LastMessage, Message as WireMessage, ReplyMessage, SendMessage,
};
use crate::media::Remote;
use crate::model::{
    ACCENT_OTHER, ACCENT_SELF, MAX_IMAGE_BYTES, MAX_IMAGES, MAX_TOTAL_BYTES, Message, Picture,
    Reaction, Room,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{Local, TimeZone};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct Redactions {
    // 老协议单发消息 ID；携带房间号的载荷必须严格限定在原房间。
    account: HashMap<String, &'static str>,
    rooms: HashMap<i64, HashMap<String, &'static str>>,
}

impl Redactions {
    pub fn remember(&mut self, room: Option<i64>, id: &str, reason: &'static str) {
        let map = match room {
            Some(room) => self.rooms.entry(room).or_default(),
            None => &mut self.account,
        };
        map.insert(id.to_owned(), reason);
    }

    pub fn reason(&self, room: i64, id: &str) -> Option<&'static str> {
        self.account
            .get(id)
            .or_else(|| self.rooms.get(&room)?.get(id))
            .copied()
    }

    pub fn record(&mut self, remote: i64, msg: &WireMessage) -> bool {
        let reason = if msg.deleted {
            "消息已撤回"
        } else if msg.flash {
            "闪照不支持查看"
        } else if msg.hide && !msg.reveal {
            "消息已隐藏"
        } else {
            return false;
        };
        self.remember(Some(remote), &msg.msg_id, reason);
        true
    }

    pub fn apply(&self, remote: i64, room: &mut Room) -> bool {
        let mut changed = false;
        for message in &mut room.messages {
            if let Some(reason) = self.reason(remote, &message.remote_id) {
                redact(message, reason);
                changed = true;
            } else if let Some(id) = &message.quote_id
                && self.reason(remote, id).is_some()
            {
                message.quote = None;
                message.quote_id = None;
            }
        }
        if let Some(reply) = &mut room.reply {
            if self.reason(remote, &reply.remote_id).is_some() {
                room.reply = None;
            } else if let Some(id) = &reply.quote_id
                && self.reason(remote, id).is_some()
            {
                reply.quote = None;
                reply.quote_id = None;
            }
        }
        if changed {
            room.lookup.invalidate();
            update_subtitle(room);
        }
        changed
    }
}

fn update_subtitle(room: &mut Room) {
    if let Some(last) = room.messages.last() {
        room.subtitle = last.text.chars().take(96).collect();
    }
}

/// 摘要正文的宽松上限：只挡大段重复，给 <IcaAt qq=…>名字</IcaAt> 这类标记留足空间。
const SUMMARY_CHARS: usize = 512;

/// 旧版 OICQ 的私聊 / 群聊消息 ID（与 history::latest_history_message_id 同形）。
/// 只用于缩小无 ID 列表摘要的失效范围，不改变正式消息撤回的账号范围。
pub fn legacy_room(id: &str) -> Option<i64> {
    if !matches!(id.len(), 24 | 28) {
        return None;
    }
    let bytes = STANDARD.decode(id).ok()?;
    let room = i64::from(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?));
    match bytes.len() {
        17 if room > 0 => Some(room),
        21 if room > 0 => Some(-room),
        _ => None,
    }
}

/// 截断时不留下半截标记，避免预览层把残缺的 <IcaAt> 当成正文显示。
fn clip(text: &str) -> String {
    if text.chars().nth(SUMMARY_CHARS).is_none() {
        return text.to_owned();
    }
    let kept: String = text.chars().take(SUMMARY_CHARS).collect();
    match kept.rfind('<') {
        Some(at) if !kept[at..].contains('>') => kept[..at].to_owned(),
        _ => kept,
    }
}

/// 列表摘要只服务冷启动预览：lastMessage 没有消息 ID，不能当成已校验历史写进 messages。
pub fn summary(last: &LastMessage, utime: i64, mine: Option<i64>) -> Option<Box<Message>> {
    let text = clip(last.content.as_deref().unwrap_or_default().trim());
    if text.is_empty() {
        return None;
    }
    let timestamp_ms = utime.max(0);
    // 时间文本优先用协议给的展示时间；缺失时才按有效的活跃时间补一个本地时刻。
    let time = match last.timestamp.as_deref().map(str::trim) {
        Some(stamp) if !stamp.is_empty() => stamp.chars().take(5).collect(),
        _ if timestamp_ms > 0 => Local
            .timestamp_millis_opt(timestamp_ms)
            .single()
            .map_or_else(String::new, |at| at.format("%H:%M").to_string()),
        _ => String::new(),
    };
    let sender_id = last.user_id.unwrap_or_default();
    let author = last
        .username
        .as_deref()
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect::<String>();
    Some(Box::new(Message {
        timestamp_ms,
        sender_id,
        avatar: author.chars().take(1).collect(),
        mine: mine.is_some_and(|uid| uid != 0 && uid == sender_id),
        author,
        time,
        text,
        ..Default::default()
    }))
}

/// 历史或推送追上摘要后就不再保留它，避免旧摘要长期驻留再把撤回前的原文带回来。
fn prune_snapshot(room: &mut Room) {
    let reached = room.snapshot.as_deref().is_some_and(|snapshot| {
        room.messages
            .last()
            .is_some_and(|last| last.timestamp_ms >= snapshot.timestamp_ms)
    });
    if reached {
        room.snapshot = None;
    }
}

pub fn command(room: &Room, remote: i64, message: &Message) -> Result<IcaCommand, &'static str> {
    let reply_to = if let Some(reply) = &room.reply {
        let original = room
            .messages
            .iter()
            .find(|m| !m.system && m.id == reply.id && m.remote_id == reply.remote_id)
            .ok_or("引用已失效，请重新选择")?;
        Some(ReplyMessage {
            msg_id: original.remote_id.clone(),
            content: original.text.clone(),
            sender_name: original
                .reply_author
                .as_ref()
                .unwrap_or(&original.author)
                .clone(),
            file: original.reply_files.last().cloned(),
            files: original.reply_files.clone(),
        })
    } else {
        None
    };
    let content = message.text.clone();
    let mentions: Vec<_> = message
        .mentions
        .iter()
        .filter(|m| room.group && m.user_id > 0 && !m.text.is_empty() && content.contains(&m.text))
        .cloned()
        .collect();
    if let Some(pending) = &message.pending_file {
        let file_data = crate::transfers::storage::load(&pending.path, pending.size)?;
        return Ok(IcaCommand::SendFileMessage {
            room_id: remote,
            content,
            reply_to,
            mentions,
            file_name: pending.name.clone(),
            file_type: pending.file_type.clone(),
            file_data,
        });
    }
    if message.file.is_some() {
        return Err("连接模式请重新选择本地文件");
    }
    if message.images.is_empty() {
        if content.trim().is_empty() {
            return Err("请输入消息");
        }
        let mut outgoing = SendMessage::new(content, remote, reply_to);
        outgoing.set_mentions(&mentions);
        return Ok(IcaCommand::SendMessage(outgoing));
    }
    if message.images.len() > MAX_IMAGES {
        return Err("一次最多发送 9 张图片");
    }
    // 全部校验通过才构造一个发送命令；绝不把失败的图文退化成纯文本或拆单。
    let mut total = 0;
    let mut images = Vec::with_capacity(message.images.len());
    for picture in &message.images {
        let bytes = picture
            .bytes
            .as_ref()
            .filter(|_| picture.remote.is_none())
            .ok_or("请先添加本地图片")?;
        if bytes.len() > MAX_IMAGE_BYTES || total + bytes.len() > MAX_TOTAL_BYTES {
            return Err("图片超出单张或合计大小限制");
        }
        total += bytes.len();
        let format = image::guess_format(bytes).map_err(|_| "无法识别图片格式")?;
        if !matches!(
            format,
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::Gif
                | image::ImageFormat::WebP
        ) {
            return Err("不支持的图片格式");
        }
        images.push((format.to_mime_type().to_owned(), bytes.clone()));
    }
    if images.len() == 1 {
        let (image_type, image_data) = images.remove(0);
        Ok(IcaCommand::SendImageMessage {
            room_id: remote,
            content,
            reply_to,
            mentions,
            image_type,
            image_data,
        })
    } else {
        Ok(IcaCommand::SendMultiImageMessage {
            room_id: remote,
            content,
            reply_to,
            mentions,
            images,
        })
    }
}

pub fn picture(url: &str, remaining: &mut usize) -> Picture {
    let failed = |reason| Picture {
        error: Some(reason),
        ..Default::default()
    };
    if let Some(data) = url.strip_prefix("data:image/") {
        let Some((_, encoded)) = data.split_once(";base64,") else {
            return failed("图片编码无效");
        };
        let limit = MAX_IMAGE_BYTES.min(*remaining);
        if encoded.len() > limit.div_ceil(3) * 4 {
            return failed("图片过大");
        }
        return match STANDARD.decode(encoded) {
            Ok(bytes) if !bytes.is_empty() && bytes.len() <= limit => {
                *remaining -= bytes.len();
                Picture::local(bytes)
            }
            _ => failed("图片数据无效"),
        };
    }
    match Remote::parse(url) {
        Some(remote) => Picture {
            remote: Some(remote),
            ..Default::default()
        },
        None => failed("不支持的图片来源"),
    }
}

fn redact(message: &mut Message, placeholder: &str) {
    message.text = placeholder.into();
    message.quote = None;
    message.quote_id = None;
    message.images.clear();
    message.reply_files.clear();
    message.downloads.clear();
    message.forward = None;
    message.raw_msg = None;
    message.code = None;
    message.markdown = false;
    message.button_rows.clear();
    message.reactions.clear();
    message.hidden = placeholder == "消息已隐藏";
    message.file = None;
    message.system = true;
}

pub fn parse_reactions(value: Option<&Value>) -> Vec<Reaction> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            })?;
            let count = item.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
            if id.is_empty() || count == 0 {
                return None;
            }
            let kind = item.get("type").and_then(Value::as_u64).unwrap_or(1) as u8;
            let clicked = item
                .get("is_clicked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(Reaction {
                id,
                kind,
                count,
                clicked,
            })
        })
        .collect()
}

pub fn parse_button_rows(value: Option<&Value>) -> Vec<Vec<(String, String)>> {
    let Some(rows) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let buttons = row.as_array()?;
            let list: Vec<(String, String)> = buttons
                .iter()
                .filter_map(|btn| {
                    let label = btn.get("label").and_then(Value::as_str)?.trim();
                    if label.is_empty() {
                        return None;
                    }
                    let url = btn
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    Some((label.to_owned(), url))
                })
                .collect();
            (!list.is_empty()).then_some(list)
        })
        .collect()
}

pub fn apply_extras(room: &mut Room, raw_messages: &[Value]) {
    let mut by_id: HashMap<String, &Value> = HashMap::new();
    for raw in raw_messages {
        let id = match raw.get("_id") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        };
        if let Some(id) = id {
            by_id.insert(id, raw);
        }
    }
    for msg in &mut room.messages {
        if msg.system {
            continue;
        }
        if let Some(raw) = by_id.get(&msg.remote_id) {
            for (pic, sticker) in msg
                .images
                .iter_mut()
                .zip(crate::media::visual::stickers(raw))
            {
                pic.sticker = sticker;
            }
            msg.markdown = raw
                .get("markdown")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            msg.button_rows = parse_button_rows(raw.get("button_rows"));
            msg.reactions = parse_reactions(raw.get("emoji_reactions"));
        }
    }
}

fn convert(
    wire: WireMessage,
    mine: Option<i64>,
    id: u64,
    remote: i64,
    blocked: &Redactions,
) -> Message {
    let mine = mine == Some(wire.sender_id);
    let forward = crate::forward::parse(&wire);
    let text = if forward.is_some() {
        crate::forward::summary(&wire.content)
    } else {
        wire.content
    };
    let raw_msg = wire.raw_msg.as_deref().cloned();
    let code = (!wire.code.is_null()).then_some(wire.code);
    let mut msg = Message {
        id,
        remote_id: wire.msg_id,
        timestamp_ms: wire.time.timestamp_millis(),
        sender_id: wire.sender_id,
        title: wire.title,
        role: wire.role,
        author: if mine {
            "我".into()
        } else {
            wire.sender_name.clone()
        },
        reply_author: mine.then_some(wire.sender_name),
        mine,
        color: if mine { ACCENT_SELF } else { ACCENT_OTHER },
        time: if wire.time_text.trim().is_empty() {
            wire.time.with_timezone(&Local).format("%H:%M").to_string()
        } else {
            wire.time_text.chars().take(5).collect()
        },
        text,
        forward,
        raw_msg,
        code,
        system: wire.system,
        ..Default::default()
    };
    msg.avatar = msg.author.chars().take(1).collect();
    if let Some(reason) = blocked.reason(remote, &msg.remote_id) {
        redact(&mut msg, reason);
        return msg;
    }
    if let Some(reply) = wire.reply
        && blocked.reason(remote, &reply.msg_id).is_none()
    {
        msg.quote_id = Some(reply.msg_id);
        let body = if reply.content.trim().is_empty()
            && (reply.file.is_some() || !reply.files.is_empty())
        {
            "[图片或附件]"
        } else {
            &reply.content
        };
        msg.quote = Some(format!("{}：{}", reply.sender_name, body));
    }
    let mut remaining = MAX_TOTAL_BYTES;
    let mut files = Vec::new();
    let mut omitted = 0;
    for mut file in wire.files {
        let kind = file.file_type.to_ascii_lowercase();
        if kind == "image" || kind.starts_with("image/") {
            if msg.images.len() >= MAX_IMAGES {
                omitted += 1;
                continue;
            }
            let mut pic = picture(&file.url, &mut remaining);
            pic.gif = kind == "image/gif"
                || file
                    .name
                    .as_deref()
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".gif"));
            msg.images.push(pic);
        } else if files.len() < MAX_IMAGES {
            msg.downloads.push(file.clone());
            files.push(file.name.clone().unwrap_or_else(|| "附件".into()));
        } else {
            omitted += 1;
            continue;
        }
        // 引用依赖原消息 ID 和附件描述。不要随引用重传内嵌图、外部 URL 或临时签名。
        file.url = String::new();
        msg.reply_files.push(file);
    }
    if omitted > 0 {
        files.push(format!("另有 {omitted} 个附件未展示"));
    }
    if !files.is_empty() {
        msg.file = Some(files.join("、"));
    }
    msg
}

/// 首屏 ACK、历史分页和实时回推可能重叠。保留本地行 ID，快照不覆盖先到的增量。
pub fn merge(
    room: &mut Room,
    messages: Vec<WireMessage>,
    mine: Option<i64>,
    next: &mut u64,
    remote: i64,
    blocked: &Redactions,
) {
    let mut ids: HashSet<_> = room.messages.iter().map(|m| m.remote_id.clone()).collect();
    let mut page = Vec::with_capacity(messages.len());
    for msg in messages {
        if !ids.insert(msg.msg_id.clone()) {
            continue;
        }
        *next += 1;
        page.push(convert(msg, mine, *next, remote, blocked));
    }
    if page.is_empty() {
        return;
    }
    // 同秒的历史必须放在现有首条之前，否则再次分页仍会使用上个游标。
    page.append(&mut room.messages);
    page.sort_by_key(|m| m.timestamp_ms);
    room.messages = page;
    prune_snapshot(room);
    update_subtitle(room);
    room.lookup.invalidate();
}

/// 更新原行之后，同一条消息的摘要、草稿引用与搜索命中都必须一起更新。
pub fn revised(room: &mut Room, index: usize) {
    let message = &room.messages[index];
    room.lookup.invalidate();
    if room
        .reply
        .as_ref()
        .is_some_and(|reply| reply.id == message.id)
    {
        room.reply = (!message.system).then(|| message.as_reference());
    }
    if index + 1 == room.messages.len() {
        room.subtitle = message.text.chars().take(96).collect();
    }
    let remote = message.remote_id.clone();
    let quote = (!message.system).then(|| format!("{}：{}", message.author, message.text));
    for other in &mut room.messages {
        if other.quote_id.as_ref() == Some(&remote) {
            other.quote.clone_from(&quote);
        }
    }
}

pub fn push(
    room: &mut Room,
    wire: WireMessage,
    mine: Option<i64>,
    next: &mut u64,
    remote: i64,
    blocked: &Redactions,
) -> bool {
    if let Some(index) = room
        .messages
        .iter()
        .position(|m| m.remote_id == wire.msg_id)
    {
        let updated = convert(wire, mine, room.messages[index].id, remote, blocked);
        // 同一个稳定行键可能被更新成另一组图，必须清除其旧缩略图和原图。
        let removed_image = !room.messages[index].images.is_empty();
        room.messages[index] = updated;
        prune_snapshot(room);
        revised(room, index);
        return removed_image;
    }
    *next += 1;
    let at = wire.at;
    let msg = convert(wire, mine, *next, remote, blocked);
    // 当前会话也可能正停在上方读历史；只有视图贴底时才清未读。
    if !msg.mine {
        // 仅在本批未读中累积提及；上批已读后不能让低优先级普通消息再次点亮徽标。
        room.at_me = (room.unread > 0 && room.at_me) || matches!(at, At::Bool(true));
        room.at_all = (room.unread > 0 && room.at_all) || matches!(at, At::All);
        // UpdateRoom 的未读快照可能先于同一条 AddMessage 到达。
        if msg.timestamp_ms > room.counted_through_ms.max(room.read_through_ms) {
            room.unread = room.unread.saturating_add(1);
        }
    }
    room.subtitle = msg.text.chars().take(96).collect();
    room.activity_ms = room.activity_ms.max(msg.timestamp_ms);
    room.messages.push(msg);
    prune_snapshot(room);
    room.lookup.invalidate();
    false
}
