//! 撤回与删除的二次确认。

use cpui::Ui;

use crate::chat::message_ops::dialogs::{CONFIRM_DIALOG, ConfirmKind};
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
    let count = chat.rooms[index].selection.ids.len();
    let (title, desc, confirm_label) = match dlg.kind {
        ConfirmKind::RecallSingle(_) => (
            "撤回消息？",
            "将向服务端请求撤回这条消息（若超出撤回时限可能失败）。".to_owned(),
            "确认撤回",
        ),
        ConfirmKind::DeleteSingle(_) => (
            "删除消息？",
            "将从会话记录中删除这条消息，不会撤回他人收到的消息。".to_owned(),
            "确认删除",
        ),
        ConfirmKind::RecallBatch => (
            "批量撤回所选消息？",
            format!("将依次请求撤回选中的 {count} 条消息。"),
            "批量撤回",
        ),
        ConfirmKind::DeleteBatch => (
            "批量删除所选消息？",
            format!("将删除选中的 {count} 条消息，删除后不可恢复。"),
            "批量删除",
        ),
    };
    let confirmed = ui
        .alert_dialog(CONFIRM_DIALOG, title)
        .description(desc)
        .cancel("取消")
        .confirm(confirm_label)
        .danger()
        .confirmed();

    if confirmed {
        match dlg.kind {
            ConfirmKind::RecallSingle(msg_id) => {
                recall_one(ui, chat, index, msg_id);
            }
            ConfirmKind::DeleteSingle(msg_id) => {
                execute_delete_ids(ui, chat, index, &[msg_id]);
            }
            ConfirmKind::RecallBatch => {
                let ids: Vec<u64> = chat.rooms[index]
                    .messages
                    .iter()
                    .filter(|m| {
                        !m.system && !m.hidden && chat.rooms[index].selection.ids.contains(&m.id)
                    })
                    .map(|m| m.id)
                    .collect();
                for id in ids {
                    recall_one(ui, chat, index, id);
                }
                chat.rooms[index].selection.ids.clear();
            }
            ConfirmKind::DeleteBatch => {
                let ids: Vec<u64> = chat.rooms[index]
                    .messages
                    .iter()
                    .filter(|m| {
                        !m.system && !m.hidden && chat.rooms[index].selection.ids.contains(&m.id)
                    })
                    .map(|m| m.id)
                    .collect();
                execute_delete_ids(ui, chat, index, &ids);
                chat.rooms[index].selection.ids.clear();
            }
        }
        return;
    }
    if ui.is_dialog_open(CONFIRM_DIALOG) {
        chat.rooms[index].selection.dialog = Some(dlg);
    }
}
