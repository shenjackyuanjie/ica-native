//! 转发中的消息仅供阅读。引用只指向同层唯一、可见的消息，不取引用载荷里的旧正文。

use chrono::{Datelike, Local};
use serde::Deserialize;
use serde_json::Value;

use crate::chat::forward::{State, card};
use crate::{
    bridge,
    ica::types::message::Message as Wire,
    model::{MAX_IMAGES, MAX_TOTAL_BYTES, Message, Room},
};

pub fn populate(room: &mut Room, rows: &[Value], parent: &str) -> State {
    if rows.is_empty() {
        return State::Error("没有可显示的聊天记录");
    }
    if let [row] = rows
        && row["_id"] == 0
        && row["senderId"] == 0
    {
        return State::Error("转发记录已失效或暂不可用");
    }
    let mut remaining = MAX_TOTAL_BYTES;
    let mut messages = Vec::with_capacity(rows.len());
    let today = Local::now().date_naive();
    for (index, row) in rows.iter().enumerate() {
        let Ok(wire) = Wire::deserialize(row) else {
            return State::Error("聊天记录格式无效");
        };
        let time = wire.time.with_timezone(&Local);
        let format = if time.date_naive() == today {
            "%H:%M:%S"
        } else if time.year() == today.year() {
            "%m/%d %H:%M:%S"
        } else {
            "%Y/%m/%d %H:%M:%S"
        };
        let mut msg = Message {
            id: index as u64 + 1,
            remote_id: wire.msg_id.clone(),
            time: time.format(format).to_string(),
            ..Default::default()
        };
        if let Some(reason) = crate::model::Visibility::from_wire(&wire).redaction() {
            msg.system = true;
            msg.text = reason.label().into();
        } else {
            msg.system = wire.system;
            msg.sender_id = wire.sender_id;
            msg.forward = card::nested(&wire, Some(parent));
            msg.author = if wire.sender_name.trim().is_empty() {
                if wire.sender_id > 0 {
                    wire.sender_id.to_string()
                } else {
                    "未知发言人".into()
                }
            } else {
                wire.sender_name
            };
            msg.text = if let Some(card) = &msg.forward {
                card.summary(&wire.content)
            } else {
                wire.content
            };
            msg.markdown = row["markdown"].as_bool() == Some(true);
            msg.quote_id = wire.reply.map(|r| r.msg_id);
            let mut files = Vec::new();
            for mut file in wire.files {
                let kind = file.file_type.to_ascii_lowercase();
                if kind == "image" || kind.starts_with("image/") {
                    if msg.images.len() < MAX_IMAGES {
                        msg.images
                            .push(bridge::messages::file_picture(&file, &mut remaining));
                        // 排版只用文件的偏移，不保留另一份内嵌图片或下载地址。
                        file.url = String::new();
                        msg.reply_files.push(file);
                    }
                } else {
                    files.push(file.name.unwrap_or_else(|| {
                        if kind.starts_with("audio") {
                            "语音"
                        } else {
                            "附件"
                        }
                        .into()
                    }));
                }
            }
            if !files.is_empty() {
                msg.file = Some(files.join("、"));
            }
        }
        messages.push(msg);
    }
    room.messages = messages;
    State::Ready
}

pub fn target(messages: &[Message], id: &str) -> Option<usize> {
    let mut matches = messages
        .iter()
        .enumerate()
        .filter(|(_, msg)| msg.remote_id == id);
    let (index, source) = matches.next()?;
    (!id.is_empty() && !source.system && matches.next().is_none()).then_some(index)
}
