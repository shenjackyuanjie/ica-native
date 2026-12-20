//! Bridge 未保留消息链时，纯图 +1 先取原图，全部可用才向来源会话提交一次。

use std::sync::{Arc, Weak};

use crate::{
    app::demo::images,
    media::{self, Quality, Request, Stamp},
    model::{Chat, Message, Picture, Room},
};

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
    remote_id: String,
    slots: Vec<Slot>,
}

pub fn is_pure_picture(msg: &Message) -> bool {
    msg.text.trim().is_empty()
        && !msg.images.is_empty()
        && !msg.visibility.flash
        && msg.file.is_none()
        && msg.code.is_none()
        && msg.forward.is_none()
        && msg
            .reply_files
            .iter()
            .all(crate::ica::types::files::MessageFile::is_image)
}

pub fn start(chat: &mut Chat, index: usize, msg: &Message) -> Result<bool, &'static str> {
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
        remote_id: msg.remote_id.clone(),
        slots,
    };
    advance_at(chat, index, pending)
}

fn advance(
    room: &mut Room,
    mut pending: Pending,
    mut load: impl FnMut(&mut Room, Request) -> Result<(), &'static str>,
) -> Result<Option<Message>, &'static str> {
    let msg = room
        .messages
        .iter()
        .find(|msg| {
            msg.id == pending.message
                && msg.remote_id == pending.remote_id
                && !msg.hidden
                && !msg.system
                && !msg.visibility.deleted
                && is_pure_picture(msg)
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
        if !same {
            return Err("原图片已变更");
        }
        if let Some(bytes) = &pic.bytes {
            images.push(Picture {
                bytes: Some(bytes.clone()),
                sticker: pic.sticker,
                gif: pic.gif,
                ..Default::default()
            });
        } else if !pic.loading {
            if slot.requested {
                return Err(pic.error.unwrap_or("原图不可用"));
            }
            missing.push(index);
        }
    }
    if images.len() == pending.slots.len() {
        return Ok(Some(Message {
            images,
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
    let room = &mut chat.rooms[index];
    if let Some(bridge) = &mut chat.bridge {
        let msg = advance(room, pending, |room, request| {
            bridge.load_picture(room, request)
        })?;
        if let Some(msg) = msg {
            bridge.submit(room, &msg, true)?;
            return Ok(true);
        }
    } else if demo {
        let limit = chat
            .preferences
            .committed_reading()
            .chat_image_limit_bytes();
        let msg = advance(room, pending, |room, request| {
            images::load(room, request, limit).ok_or("演示原图不可用")?;
            Ok(())
        })?;
        if let Some(msg) = msg {
            let reply = chat.rooms[index].reply.take();
            let sent = chat.send_at(index, msg);
            chat.rooms[index].reply = reply;
            return sent.then_some(true).ok_or("演示消息未发送");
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
