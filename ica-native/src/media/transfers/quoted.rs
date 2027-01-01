//! 引用附件绑定原会话、引用行和原消息；另存选定目录后重新检查，不信任过期目录请求。

use std::{path::PathBuf, sync::Arc};

use cpui::{FileDialog, FileDialogOutcome, Ui, Window};

use super::{queue, storage};
use crate::{
    directory::Key,
    ica::types::{files::MessageFile, message::ReplyMessage},
    media::{viewer, voice},
    model::{Chat, Message, Mode, Room},
};

#[derive(Clone, PartialEq, Eq)]
pub struct Attachment {
    pub file: MessageFile,
    original: Option<Arc<[u8]>>,
}

impl From<MessageFile> for Attachment {
    fn from(file: MessageFile) -> Self {
        Self {
            file,
            original: None,
        }
    }
}

pub struct Save {
    key: Key,
    dialog: u64,
    window: Window,
    uin: Option<i64>,
    generation: Option<u64>,
    row: u64,
    reference: String,
    slot: usize,
    attachment: Attachment,
}

fn available(msg: &Message) -> bool {
    !msg.system && !msg.hidden && msg.visibility.redaction().is_none()
}

fn reference(msg: &Message) -> Option<&str> {
    msg.quote_id.as_deref().filter(|id| {
        available(msg) && msg.quote.is_some() && !id.is_empty() && *id != msg.remote_id
    })
}

/// 只用同一房间的可见原消息；如果原消息未加载，则核对协议原始引用标识后再取附件。
/// `Message::reply_files` 是本条消息用于重发的描述，绝不是被引用消息的附件。
pub fn attachments(msg: &Message, original: Option<&Message>) -> Vec<Attachment> {
    let Some(id) = reference(msg) else {
        return Vec::new();
    };
    if let Some(original) = original {
        if original.remote_id != id || !available(original) || original.id == msg.id {
            return Vec::new();
        }
        // 图片不再限张数，按顺序消耗描述，避免为每个槽位从头扫描。
        let mut descriptions = original.reply_files.iter().filter(|file| file.is_image());
        return original
            .downloads
            .iter()
            .cloned()
            .map(Into::into)
            .chain(original.images.iter().enumerate().map(|(slot, pic)| {
                let mut file = descriptions.next().cloned().unwrap_or_default();
                let original = pic.bytes.clone();
                file.size = original
                    .as_ref()
                    .map(|bytes| bytes.len() as i64)
                    .or_else(|| pic.original_size.and_then(|size| i64::try_from(size).ok()));
                file.url = viewer::source_url(pic).unwrap_or_default().to_owned();
                if file.name.is_none() {
                    let ext =
                        match image::guess_format(original.as_deref().unwrap_or_default()).ok() {
                            Some(image::ImageFormat::Jpeg) => "jpg",
                            Some(image::ImageFormat::Gif) => "gif",
                            Some(image::ImageFormat::WebP) => "webp",
                            Some(image::ImageFormat::Png) => "png",
                            _ => match file.file_type.as_str() {
                                "image/jpeg" => "jpg",
                                "image/gif" => "gif",
                                "image/webp" => "webp",
                                "image/png" => "png",
                                _ => "bin",
                            },
                        };
                    file.name = Some(format!("引用图片-{}.{ext}", slot + 1));
                }
                if !file.is_image() {
                    file.file_type = "image/*".into();
                }
                Attachment { file, original }
            }))
            .collect();
    }
    let reply = msg
        .wire
        .as_ref()
        .and_then(|wire| wire.get("replyMessage"))
        .and_then(|wire| serde_json::from_value::<ReplyMessage>(wire.clone()).ok());
    let Some(reply) = reply.filter(|reply| reply.msg_id == id) else {
        return Vec::new();
    };
    let files = if reply.files.is_empty() {
        reply.file.into_iter().collect()
    } else {
        reply.files
    };
    let mut other = 0;
    files
        .into_iter()
        .filter(|file| {
            if file.is_image() {
                return true;
            }
            other += 1;
            other <= crate::model::MAX_NON_IMAGE_FILES
        })
        .map(Into::into)
        .collect()
}

fn exact_attachment(
    chat: &Chat,
    room: &Room,
    row: u64,
    id: &str,
    slot: usize,
) -> Option<Attachment> {
    let msg = room.messages.iter().find(|candidate| candidate.id == row)?;
    if reference(msg)? != id
        || chat
            .bridge
            .as_ref()
            .is_some_and(|bridge| bridge.redacted(room.account, room.remote_id, id))
    {
        return None;
    }
    let source = room
        .messages
        .iter()
        .find(|candidate| candidate.remote_id == id);
    attachments(msg, source).into_iter().nth(slot)
}

/// 任何远端附件都只交给应用内受限下载；群文件优先解析 fid，不复用可能过期的签名。
fn prepare(chat: &Chat, room: &Room, target: &Attachment) -> super::Result<MessageFile> {
    let mut file = target.file.clone();
    if target.original.is_some()
        || crate::app::demo::bundled_demo_file(chat.mode(), &file).is_some()
    {
        return Ok(file);
    }
    let valid_link = storage::validate(&file.url).is_ok();
    let fid_usable = !file.is_image()
        && !voice::is_audio(&file)
        && file.fid.as_ref().is_some_and(|id| {
            !id.trim().is_empty() && id.len() <= 4096 && !id.chars().any(char::is_control)
        });
    if fid_usable && (room.group || !valid_link) && chat.mode() == Mode::Live {
        file.url.clear();
        return Ok(file);
    }
    if valid_link {
        return Ok(file);
    }
    Err("引用附件地址不可用或不可信，请打开原消息重新获取")
}

pub fn request(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    row: u64,
    slot: usize,
    expected: Attachment,
    save_as: bool,
) {
    let room = &chat.rooms[index];
    let Some(id) = room
        .messages
        .iter()
        .find(|msg| msg.id == row)
        .and_then(reference)
    else {
        ui.toast("引用附件来源已失效").warning();
        return;
    };
    if exact_attachment(chat, room, row, id, slot).as_ref() != Some(&expected) {
        ui.toast("引用附件来源已失效").warning();
        return;
    }
    if let Err(error) = prepare(chat, room, &expected) {
        ui.toast(error).warning();
        return;
    }
    if !save_as {
        start(ui, chat, index, expected, None);
        return;
    }
    let key = Key::of(room);
    chat.transfers.next_request = chat.transfers.next_request.wrapping_add(1);
    let dialog = chat.transfers.next_request;
    chat.transfers.pending_quoted_save = Some(Save {
        key,
        dialog,
        window: ui.window(),
        uin: chat.account_uid(key.account),
        generation: chat
            .bridge
            .as_ref()
            .map(|bridge| bridge.generation(key.account)),
        row,
        reference: id.to_owned(),
        slot,
        attachment: expected,
    });
    ui.show_file_dialog(
        ("transfer-quoted-save-as", dialog),
        FileDialog::open_folder().title("选择保存引用附件的文件夹"),
    );
}

fn start(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    target: Attachment,
    folder: Option<PathBuf>,
) {
    let file = match prepare(chat, &chat.rooms[index], &target) {
        Ok(file) => file,
        Err(error) => {
            ui.toast(error).warning();
            return;
        }
    };
    let destination = queue::destination(chat, index, folder.clone());
    if let Err(error) = storage::local(&destination) {
        ui.toast(error).warning();
        return;
    }
    if let Some(original) = target.original {
        queue::save_quoted_image(ui, chat, index, &file, destination, &original);
    } else {
        queue::start_download(ui, chat, index, &file, folder, false);
    }
}

pub fn show_save(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(pending) = chat
        .transfers
        .pending_quoted_save
        .as_ref()
        .filter(|save| save.window == ui.window())
    else {
        return;
    };
    let folder = match ui.file_dialog_outcome(("transfer-quoted-save-as", pending.dialog)) {
        Some(FileDialogOutcome::Chosen(paths)) => paths.first().cloned(),
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => None,
        _ => return,
    };
    let pending = chat.transfers.pending_quoted_save.take().unwrap();
    let Some(folder) = folder else {
        return;
    };
    let owner = pending.key.account;
    if pending.uin == chat.account_uid(owner)
        && pending.generation == chat.bridge.as_ref().map(|bridge| bridge.generation(owner))
        && let Some(index) = pending.key.index(chat)
        && exact_attachment(
            chat,
            &chat.rooms[index],
            pending.row,
            &pending.reference,
            pending.slot,
        )
        .as_ref()
            == Some(&pending.attachment)
    {
        start(ui, chat, index, pending.attachment, Some(folder));
    } else {
        ui.toast("引用附件的账号、会话或来源已变化，未保存")
            .warning();
    }
}
