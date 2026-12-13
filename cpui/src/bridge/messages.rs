//! 协议消息与视图消息之间的单向转换。保留原始字符串 ID 做分页、去重、引用。

use crate::ica::IcaCommand;
use crate::ica::types::message::{At, Message as WireMessage, ReplyMessage, SendMessage};
use crate::model::{Message, Room};
use base64::{Engine as _, engine::general_purpose::STANDARD};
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

    fn reason(&self, room: i64, id: &str) -> Option<&'static str> {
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

pub fn command(room: &Room, remote: i64, message: &Message) -> Result<IcaCommand, &'static str> {
    if message.file.is_some() {
        return Err("连接模式暂不支持普通文件");
    }
    let reply_to = if let Some(reply) = &room.reply {
        let original = room
            .messages
            .iter()
            .find(|m| !m.system && m.id == reply.id && m.remote_id == reply.remote_id)
            .ok_or("引用已失效，请重新选择")?;
        Some(ReplyMessage {
            msg_id: original.remote_id.clone(),
            content: original.text.clone(),
            sender_name: original.author.clone(),
            file: None,
            files: Vec::new(),
        })
    } else {
        None
    };
    let content = message.text.clone();
    if let Some(bytes) = &message.image {
        let format = image::guess_format(bytes).map_err(|_| "无法识别图片格式")?;
        Ok(IcaCommand::SendImageMessage {
            room_id: remote,
            content,
            reply_to,
            mentions: Vec::new(),
            image_type: format.to_mime_type().into(),
            image_data: bytes.as_slice().into(),
        })
    } else if content.trim().is_empty() {
        Err("请输入消息")
    } else {
        Ok(IcaCommand::SendMessage(SendMessage::new(
            content, remote, reply_to,
        )))
    }
}

fn redact(message: &mut Message, placeholder: &str) {
    message.text = placeholder.into();
    message.quote = None;
    message.quote_id = None;
    message.image = None;
    message.file = None;
    message.system = true;
}

fn convert(
    wire: WireMessage,
    mine: Option<i64>,
    id: u64,
    remote: i64,
    blocked: &Redactions,
) -> Message {
    let mine = mine == Some(wire.sender_id);
    let mut msg = Message {
        id,
        remote_id: wire.msg_id,
        timestamp_ms: wire.time.timestamp_millis(),
        author: if mine { "我".into() } else { wire.sender_name },
        mine,
        color: if mine { 0x4760D9 } else { 0x368677 },
        time: wire.time_text.chars().take(5).collect(),
        text: wire.content,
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
        msg.quote = Some(format!("{}：{}", reply.sender_name, reply.content));
    }
    if let Some(file) = wire.files.first() {
        // 不根据收到的任意地址发起网络或本地文件请求；内嵌图片可直接交给视图。
        if let Some((_, data)) = file
            .url
            .strip_prefix("data:image/")
            .and_then(|s| s.split_once(";base64,"))
            && data.len() <= 16 * 1024 * 1024
        {
            msg.image = STANDARD.decode(data).ok();
        }
        if msg.image.is_none() {
            msg.file = Some(file.name.clone().unwrap_or_else(|| {
                if file.file_type.starts_with("image") {
                    "图片".into()
                } else {
                    "附件".into()
                }
            }));
        }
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
        room.reply = (!message.system).then(|| message.clone());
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
        let removed_image = room.messages[index].image.is_some()
            && (updated.system || room.messages[index].image != updated.image);
        room.messages[index] = updated;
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
        room.unread = room.unread.saturating_add(1);
    }
    room.subtitle = msg.text.chars().take(96).collect();
    room.messages.push(msg);
    room.lookup.invalidate();
    false
}
