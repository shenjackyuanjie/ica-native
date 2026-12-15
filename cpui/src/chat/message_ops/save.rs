//! 单张与批量保存图片的文件对话框处理。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use cpui::{FileDialogOutcome, Ui};

use crate::model::{Chat, Message};

pub fn poll_single(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let rid = chat.rooms[index].id;
    let Some((msg_id, slot)) = chat.rooms[index].selection.save_image else {
        return;
    };
    match ui.file_dialog_outcome(("msg-ops-save-single", rid)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            chat.rooms[index].selection.save_image = None;
            if let Some(path) = paths.first()
                && let Some(bytes) = chat.rooms[index]
                    .messages
                    .iter()
                    .find(|m| m.id == msg_id && !m.system && !m.hidden)
                    .and_then(|m| m.images.get(slot))
                    .and_then(|p| p.bytes.as_deref())
            {
                let res = std::fs::write(path, bytes);
                if res.is_ok() {
                    ui.toast("已保存图片").success();
                } else {
                    ui.toast("保存图片失败，请检查目录权限").warning();
                }
            }
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            chat.rooms[index].selection.save_image = None;
        }
        Some(_) | None => {}
    }
}

pub fn poll_batch(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let rid = chat.rooms[index].id;
    if !chat.rooms[index].selection.save_batch_pending {
        return;
    }
    match ui.file_dialog_outcome(("msg-ops-save-batch", rid)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            chat.rooms[index].selection.save_batch_pending = false;
            if let Some(folder) = paths.first() {
                let selected_ids = chat.rooms[index].selection.ids.clone();
                let msgs: Vec<Message> = chat.rooms[index]
                    .messages
                    .iter()
                    .filter(|m| !m.system && !m.hidden && selected_ids.contains(&m.id))
                    .cloned()
                    .collect();
                match save_selected_images(folder, &msgs) {
                    Ok(0) => {
                        ui.toast("所选消息中没有已加载的本地图片").warning();
                    }
                    Ok(n) => {
                        chat.rooms[index].selection.ids.clear();
                        ui.toast(format!("已批量保存 {n} 张图片")).success();
                    }
                    Err(e) => {
                        ui.toast(e).warning();
                    }
                }
            }
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            chat.rooms[index].selection.save_batch_pending = false;
        }
        Some(_) | None => {}
    }
}

fn save_selected_images(folder: &Path, msgs: &[Message]) -> Result<usize, &'static str> {
    let mut saved = 0usize;
    for msg in msgs {
        for (slot, pic) in msg.images.iter().enumerate() {
            let Some(bytes) = pic.bytes.as_deref() else {
                continue;
            };
            let ext = match image::guess_format(bytes) {
                Ok(image::ImageFormat::Png) => "png",
                Ok(image::ImageFormat::Gif) => "gif",
                Ok(image::ImageFormat::WebP) => "webp",
                _ => "jpg",
            };
            let mut target = folder.join(format!("ica-{}-{}.{ext}", msg.id, slot + 1));
            let mut serial = 1usize;
            while target.exists() && serial < 1000 {
                target = folder.join(format!("ica-{}-{}-{serial}.{ext}", msg.id, slot + 1));
                serial += 1;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|_| "无法写入选定文件夹，请检查权限")?;
            file.write_all(bytes)
                .and_then(|()| file.sync_all())
                .map_err(|_| "保存图片时写入失败")?;
            saved += 1;
        }
    }
    Ok(saved)
}
