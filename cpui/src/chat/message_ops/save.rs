//! 单张图片的文件对话框处理。

use cpui::{FileDialogOutcome, Ui};

use crate::model::Chat;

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
