//! 编辑已有消息：进入编辑态与提交重发。

use std::sync::Arc;

use cpui::Ui;

use crate::bridge::messages::{apply_quote, reply_payload};
use crate::chat::composer::Editing;
use crate::chat::message_ops::{Action, events};
use crate::ica::{
    IcaCommand,
    types::message::{ReplyMessage, SendMessage},
};
use crate::media::{self, Quality, Request};
use crate::model::{Chat, MAX_IMAGE_BYTES, MAX_IMAGES, MAX_TOTAL_BYTES, Message, Picture, Room};

pub fn begin_edit(chat: &mut Chat, index: usize, message_id: u64) -> Result<(), &'static str> {
    let room = chat.rooms.get(index).ok_or("会话已失效")?;
    let online = edit_mode(chat, room)?;
    begin_edit_room(&mut chat.rooms[index], message_id, online)
}

/// 只读模式或未确认的在线会话不能进入编辑。演示消息则不需要远端 ID。
pub fn edit_mode(chat: &Chat, room: &Room) -> Result<bool, &'static str> {
    if chat.is_read_only() {
        return Err("只读历史库不能编辑消息");
    }
    if chat
        .bridge
        .as_ref()
        .is_some_and(|bridge| !bridge.can_dispatch(room))
    {
        return Err("连接不可用，无法编辑重发");
    }
    Ok(chat.is_live())
}

pub fn begin_edit_room(room: &mut Room, message_id: u64, online: bool) -> Result<(), &'static str> {
    if !room.draft.is_empty() || room.reply.is_some() {
        return Err("请先处理当前草稿或引用，再编辑上一条消息");
    }
    let Some(msg) = room
        .messages
        .iter()
        .find(|m| m.id == message_id && editable_source(m, online))
        .cloned()
    else {
        return Err("该消息不支持编辑重发");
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
        source_version: msg.content_version,
        has_original_images: !msg.images.is_empty(),
        sending: false,
    });
    room.draft.set_manual_retry(false);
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
    Ok(())
}

pub fn editable_source(msg: &Message, online: bool) -> bool {
    msg.mine
        && super::Selection::selectable(msg)
        && (!online || !msg.remote_id.trim().is_empty())
        && msg.file.is_none()
        && msg.downloads.is_empty()
        && msg.code.is_none()
        && msg.forward.is_none()
        && msg.button_rows.is_empty()
        && (!msg.text.trim().is_empty() || !msg.images.is_empty())
}

fn edit_reply(room: &Room, source: &Message) -> Result<Option<ReplyMessage>, &'static str> {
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
    if !reply.remote_id.is_empty() && source.quote_id.as_deref() == Some(reply.remote_id.as_str()) {
        Ok(Some(reply_payload(reply)))
    } else {
        Err("引用已失效，请重新选择")
    }
}

pub fn submit_edit(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(editing) = chat.rooms[index].draft.editing.clone() else {
        return;
    };
    if chat.is_read_only() {
        ui.toast("只读历史库不能编辑消息").warning();
        return;
    }
    let demo = chat.is_demo();
    let limit = chat
        .preferences
        .committed_reading()
        .chat_image_limit_bytes();
    let room = &mut chat.rooms[index];
    if editing.sending
        || room
            .selection
            .extra
            .pending
            .contains_key(&editing.remote_id)
    {
        return;
    }
    // CPUI 无法区分按住 Enter 和新的按键。等待原图、派发失败或结果不明后，
    // 不让相同草稿自动重发；用户可点击发送，或修改草稿后再按发送键。
    room.draft.set_manual_retry(true);
    let Some(source) = room.messages.iter().find(|m| {
        m.id == editing.local_id
            && m.remote_id == editing.remote_id
            && m.content_version == editing.source_version
            && editable_source(m, !demo)
    }) else {
        ui.toast("原消息已变更，请重新进入编辑").warning();
        return;
    };
    let parts = room.draft.message_parts();
    let content = parts.text.trim().to_owned();
    if content.is_empty() && source.images.is_empty() && parts.images.is_empty() {
        ui.toast("请输入修改后的内容").warning();
        return;
    }
    if source.file.is_some() || parts.file.is_some() {
        ui.toast("暂不支持编辑重发带其他附件或未完整加载的消息")
            .warning();
        return;
    }

    let remote_room = room.remote_id;
    let reply = match edit_reply(room, source) {
        Ok(reply) => reply,
        Err(error) => {
            ui.toast(error).warning();
            return;
        }
    };
    if demo {
        if let Some(msg) = room.messages.iter_mut().find(|m| m.id == editing.local_id) {
            msg.text = content;
            msg.content_version = msg.content_version.wrapping_add(1);
            if !parts.images.is_empty() {
                msg.images.extend(parts.images);
            }
            msg.mentions = parts.mentions;
            apply_quote(msg, reply, remote_room, &Default::default());
        }
        room.draft.editing = None;
        room.draft.text.clear();
        room.draft.clear_attachments();
        room.draft.set_manual_retry(false);
        room.reply = None;
        room.lookup.invalidate();
        ui.toast("已编辑重发（演示）").success();
        return;
    }

    if editing.remote_id.is_empty() {
        ui.toast("该消息缺少远端 ID，无法编辑重发").warning();
        return;
    }

    let as_sticker =
        parts.images.is_empty() && matches!(source.images.as_slice(), [pic] if pic.sticker);
    let images = match prepare_images(&source.images, &parts.images, limit) {
        Ok(PreparedImages::Ready(images)) => images,
        Ok(PreparedImages::Waiting(missing)) => {
            load_originals(ui, chat, index, editing.local_id, missing, limit);
            return;
        }
        Err(error) => {
            ui.toast(error).warning();
            return;
        }
    };

    let mut outgoing = SendMessage::new(content.clone(), remote_room, reply);
    outgoing.sticker = as_sticker;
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

type ImageData = (String, Arc<[u8]>);

enum PreparedImages {
    Ready(Vec<ImageData>),
    Waiting(Vec<usize>),
}

fn prepare_images(
    originals: &[Picture],
    appended: &[Picture],
    download_limit: u64,
) -> Result<PreparedImages, &'static str> {
    let count = originals.len() + appended.len();
    if count > MAX_IMAGES {
        return Err("原图与追加图片合计不能超过 9 张");
    }
    let mut images = Vec::with_capacity(count);
    let mut missing = Vec::new();
    let mut total = 0;
    for (index, pic) in originals.iter().chain(appended).enumerate() {
        if pic.external.is_some() {
            return Err("外链图片无法安全编辑重发");
        }
        // preview 只用于显示。哪怕只有一张原图缺失，也不能提交其余图片。
        let Some(bytes) = &pic.bytes else {
            if index >= originals.len() || pic.remote.is_none() {
                return Err("缺少原图，未提交编辑重发");
            }
            if pic
                .image_limit
                .and_then(|reason| reason.repeat_rejection(download_limit))
                .is_some()
            {
                return Err("原图超出加载限制，未提交编辑重发");
            }
            if !pic.loading {
                missing.push(index);
            }
            continue;
        };
        if bytes.len() > MAX_IMAGE_BYTES
            || total + bytes.len() > MAX_TOTAL_BYTES
            || (pic.remote.is_some() && bytes.len() as u64 > download_limit)
        {
            return Err("原图或追加图片超出大小限制，未提交编辑重发");
        }
        total += bytes.len();
        let format = image::guess_format(bytes).map_err(|_| "无法识别图片格式")?;
        images.push((format.to_mime_type().to_owned(), bytes.clone()));
    }
    Ok(if images.len() == count {
        PreparedImages::Ready(images)
    } else {
        PreparedImages::Waiting(missing)
    })
}

fn load_originals(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    message: u64,
    missing: Vec<usize>,
    download_limit: u64,
) {
    let Some(bridge) = &mut chat.bridge else {
        ui.toast("连接不可用，编辑草稿已保留").warning();
        return;
    };
    let room = &mut chat.rooms[index];
    for index in missing {
        let request = Request {
            message,
            index,
            quality: Quality::Original,
        };
        match bridge.load_repeat_picture(room, request, download_limit) {
            Ok(()) => {}
            Err(media::BUSY) => break,
            Err(error) => {
                ui.toast(error).warning();
                return;
            }
        }
    }
    ui.toast("原图尚未就绪，加载完成后请点击发送");
    ui.request_repaint();
}
