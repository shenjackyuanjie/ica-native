//! 编辑已有消息：进入编辑态与提交重发。

use cpui::Ui;

use crate::bridge::messages::{apply_quote, reply_payload};
use crate::chat::composer::Editing;
use crate::chat::message_ops::{Action, events};
use crate::ica::{
    IcaCommand,
    types::message::{ReplyMessage, SendMessage},
};
use crate::model::{Chat, MAX_IMAGE_BYTES, MAX_IMAGES, MAX_TOTAL_BYTES, Message, Room};

pub fn begin_edit(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index) {
        begin_edit_room(room, message_id);
    }
}

pub fn begin_edit_room(room: &mut Room, message_id: u64) {
    let Some(msg) = room
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system && !m.hidden)
        .cloned()
    else {
        return;
    };
    let text = room
        .selection
        .extra
        .edits
        .remove(&message_id)
        .unwrap_or_else(|| msg.text.clone());
    room.draft.editing = Some(Editing {
        local_id: msg.id,
        remote_id: msg.remote_id,
        sending: false,
    });
    room.draft.text = text;
    room.reply = msg
        .quote_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .and_then(|id| {
            if let Some(original) = room.messages.iter().find(|m| m.remote_id == id) {
                return (!original.system && !original.hidden).then(|| original.as_reference());
            }
            // 最近一页可能只含回复本身。使用已收回复内的摘要，不拉历史也不伪造本地编号。
            let author = msg.quote_author.unwrap_or_default();
            let quote = msg.quote.as_deref().unwrap_or_default();
            let text = quote
                .strip_prefix(&format!("{author}："))
                .unwrap_or(quote)
                .to_owned();
            Some(Message {
                remote_id: id.to_owned(),
                author,
                text,
                ..Default::default()
            })
        });
}

fn edit_reply(room: &Room, editing: &Editing) -> Result<Option<ReplyMessage>, &'static str> {
    let Some(reply) = &room.reply else {
        return Ok(None);
    };
    if let Some(original) = room.messages.iter().find(|m| {
        if reply.remote_id.is_empty() {
            m.id == reply.id
        } else {
            m.remote_id == reply.remote_id
        }
    }) {
        return if !original.system && !original.hidden {
            Ok(Some(reply_payload(original)))
        } else {
            Err("引用已失效，请重新选择")
        };
    }
    // 只有当前编辑对象原本就引用该远端 ID 时，才允许没有本地原消息的引用。
    if !reply.remote_id.is_empty()
        && room.messages.iter().any(|m| {
            m.id == editing.local_id
                && m.remote_id == editing.remote_id
                && !m.system
                && !m.hidden
                && m.quote_id.as_deref() == Some(reply.remote_id.as_str())
        })
    {
        Ok(Some(reply_payload(reply)))
    } else {
        Err("引用已失效，请重新选择")
    }
}

pub fn submit_edit(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(editing) = chat.rooms[index].draft.editing.clone() else {
        return;
    };
    let parts = chat.rooms[index].draft.message_parts();
    let content = parts.text.trim().to_owned();
    if content.is_empty() && parts.images.is_empty() {
        ui.toast("请输入修改后的内容").warning();
        return;
    }

    if chat.is_read_only() {
        ui.toast("只读历史库不能编辑消息").warning();
        return;
    }
    let remote_room = chat.rooms[index].remote_id;
    let reply = match edit_reply(&chat.rooms[index], &editing) {
        Ok(reply) => reply,
        Err(error) => {
            ui.toast(error).warning();
            return;
        }
    };
    if chat.is_demo() {
        if let Some(msg) = chat.rooms[index]
            .messages
            .iter_mut()
            .find(|m| m.id == editing.local_id)
        {
            msg.text = content;
            msg.content_version = msg.content_version.wrapping_add(1);
            if !parts.images.is_empty() {
                msg.images.extend(parts.images);
            }
            msg.mentions = parts.mentions;
            apply_quote(msg, reply, remote_room, &Default::default());
        }
        chat.rooms[index].draft.editing = None;
        chat.rooms[index].draft.text.clear();
        chat.rooms[index].draft.clear_attachments();
        chat.rooms[index].reply = None;
        chat.rooms[index].lookup.invalidate();
        ui.toast("已编辑重发（演示）").success();
        return;
    }

    if editing.remote_id.is_empty() {
        ui.toast("该消息缺少远端 ID，无法编辑重发").warning();
        return;
    }

    let mut images = Vec::with_capacity(parts.images.len());
    let mut total = 0usize;
    for pic in &parts.images {
        let Some(bytes) = pic.bytes.as_ref() else {
            continue;
        };
        if bytes.len() > MAX_IMAGE_BYTES || total + bytes.len() > MAX_TOTAL_BYTES {
            ui.toast("图片超出大小限制").warning();
            return;
        }
        total += bytes.len();
        let Ok(fmt) = image::guess_format(bytes) else {
            ui.toast("无法识别图片格式").warning();
            return;
        };
        images.push((fmt.to_mime_type().to_owned(), bytes.clone()));
    }
    if images.len() > MAX_IMAGES {
        ui.toast("一次最多附加 9 张图片").warning();
        return;
    }

    let mut outgoing = SendMessage::new(content.clone(), remote_room, reply);
    outgoing.set_mentions(&parts.mentions);
    let cmd = IcaCommand::EditAndResendMessage {
        message: outgoing,
        images,
        message_id: editing.remote_id.clone(),
    };
    if chat.submit_to_room(index, cmd) {
        if let Some(ed) = &mut chat.rooms[index].draft.editing {
            ed.sending = true;
        }
        chat.rooms[index].selection.extra.pending.insert(
            editing.remote_id,
            events::Pending {
                local: editing.local_id,
                action: Action::Edit,
                edit: content,
                rollback: None,
                needs_fetch: false,
                fetching: false,
            },
        );
        ui.toast("正在提交编辑重发…");
    } else {
        ui.toast("连接不可用，编辑草稿已保留").warning();
    }
}
