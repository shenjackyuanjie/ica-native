//! 批量保存：按当前筛选收集已加载原图，写入用户选定的目录。

use std::path::Path;

use crate::media::gallery::{Entry, collect_entries, save_gallery_images};
use crate::model::Chat;
use cpui::{FileDialog, FileDialogOutcome, Ui};

pub fn take_pending(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some((account, room)) = chat.gallery.pending_batch_save else {
        return;
    };
    if (account, room) != (chat.rooms[index].account, chat.rooms[index].id) {
        return;
    }
    match ui.file_dialog_outcome(("gallery-batch-save", room)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            chat.gallery.pending_batch_save = None;
            // 先取出目录，结束对文件对话框结果的借用，再回到 ui 上提示结果。
            let folder = paths.first().cloned();
            if let Some(folder) = folder {
                save_selected(ui, chat, index, &folder);
            }
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            chat.gallery.pending_batch_save = None;
        }
        Some(_) | None => {}
    }
}

pub fn trigger(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let account = chat.rooms[index].account;
    let room = chat.rooms[index].id;
    chat.gallery.pending_batch_save = Some((account, room));
    ui.show_file_dialog(
        ("gallery-batch-save", room),
        FileDialog::open_folder().title("选择保存图片的文件夹"),
    );
}

fn save_selected(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, folder: &Path) {
    let all = collect_entries(&chat.rooms[index], &chat.gallery.remote.messages);
    let category = chat.gallery.category;
    let month = chat.gallery.month.clone();
    let filtered: Vec<Entry> = all
        .into_iter()
        .filter(|entry| entry.matches(category, month.as_deref()))
        .collect();
    match save_gallery_images(folder, &filtered, |base| {
        crate::preferences::image_filename_stem(chat, base)
    }) {
        Ok(0) => {
            ui.toast("没有可保存的原图，请先点开大图加载").warning();
        }
        Ok(saved) => {
            ui.toast(format!("已批量保存 {saved} 张图片")).success();
        }
        Err(error) => {
            ui.toast(error).warning();
        }
    }
}
