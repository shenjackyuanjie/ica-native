//! 撤回与删除的二次确认。

use cpui::Ui;

use crate::chat::message_ops::dialogs::{CONFIRM_DIALOG, ConfirmKind};
use crate::chat::message_ops::recall::{batch_count, recall_batch};
use crate::chat::message_ops::{execute_delete_ids, recall_one};
use crate::model::Chat;

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.dialog.take() else {
        if ui.is_dialog_open(CONFIRM_DIALOG) {
            ui.close_dialog(CONFIRM_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(CONFIRM_DIALOG);
    }
    let room = &chat.rooms[index];
    let delete_ids = (dlg.kind == ConfirmKind::DeleteBatch).then(|| room.selection.ordered(room));
    let confirmed = match dlg.kind {
        ConfirmKind::RecallBatch => show_batch_recall(ui, chat, index),
        ConfirmKind::RecallSingle(_) => confirm(
            ui,
            "撤回消息？",
            if chat.is_demo() {
                "离线演示：仅在本地撤回这条消息。"
            } else {
                "将向服务端请求撤回这条消息（若超出撤回时限可能失败）。"
            },
            "确认撤回",
        ),
        ConfirmKind::DeleteSingle(_) => confirm(
            ui,
            "删除消息？",
            "将从会话记录中删除这条消息，不会撤回他人收到的消息。",
            "确认删除",
        ),
        ConfirmKind::DeleteBatch => confirm(
            ui,
            "批量删除所选消息？",
            format_args!(
                "将删除选中的 {} 条消息，删除后不可恢复。",
                delete_ids.as_ref().map_or(0, Vec::len)
            ),
            "批量删除",
        ),
    };

    if confirmed {
        match dlg.kind {
            ConfirmKind::RecallSingle(msg_id) => {
                recall_one(ui, chat, index, msg_id);
            }
            ConfirmKind::DeleteSingle(msg_id) => {
                execute_delete_ids(ui, chat, index, &[msg_id]);
            }
            ConfirmKind::RecallBatch => {
                recall_batch(ui, chat, index);
            }
            ConfirmKind::DeleteBatch => {
                if let Some(ids) = delete_ids.filter(|ids| !ids.is_empty()) {
                    execute_delete_ids(ui, chat, index, &ids);
                }
                chat.rooms[index].selection.ids.clear();
            }
        }
        return;
    }
    if ui.is_dialog_open(CONFIRM_DIALOG) {
        chat.rooms[index].selection.dialog = Some(dlg);
    }
}

fn confirm(ui: &mut Ui<'_>, title: &str, desc: impl std::fmt::Display, label: &str) -> bool {
    ui.alert_dialog(CONFIRM_DIALOG, title)
        .description(desc)
        .cancel("取消")
        .confirm(label)
        .danger()
        .confirmed()
}

fn show_batch_recall(ui: &mut Ui<'_>, chat: &Chat, index: usize) -> bool {
    let count = batch_count(chat, index);
    let selected = chat.rooms[index].selection.ids.len();
    let skipped = selected - count;
    let mut close = false;
    let mut confirmed = false;
    ui.dialog(CONFIRM_DIALOG)
        .title("批量撤回所选消息？")
        .children(|ui| {
            ui.column().w_fill().gap(12).children(|ui| {
                ui.text(format!(
                    "已选 {selected} 条，可撤回 {count} 条，{skipped} 条不可撤回。"
                ));
                ui.text(if count == 0 {
                    "当前没有可操作的消息，不会执行撤回。"
                } else if chat.is_demo() {
                    "离线演示：只在本地撤回可操作的消息。"
                } else {
                    "仅向服务端提交可撤回的消息；实际结果以服务端为准。"
                });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    close = ui.button("取消").outline().clicked();
                    confirmed = ui
                        .button("确认批量撤回")
                        .danger()
                        .disabled(count == 0)
                        .clicked();
                });
            });
        });
    if close || confirmed {
        ui.close_dialog(CONFIRM_DIALOG);
    }
    confirmed
}
