//! 多选工具条、消息操作弹窗与延时撤回提示的统一入口。

use std::time::{Duration, Instant};

use cpui::{FileDialog, IconName, Shortcut, Ui};

use crate::app::windows;
use crate::chat::message_ops::{
    dialogs,
    share::{open_forward, open_raw_card},
    tick,
};
use crate::model::{Chat, Room};

/// 多选时替换输入框，防止复制或取消操作意外发送草稿；同时驱动弹窗与延时撤回提示。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    let Some(index) = windows::index(chat, ui.window()) else {
        return false;
    };
    if ui.shortcut_pressed(Shortcut::command('j').shift()) {
        open_raw_card(chat, index);
    }
    tick(chat);
    dialogs::show_all(ui, chat, index);

    if !chat.rooms[index].selection.delayed.is_empty() {
        let now = Instant::now();
        let next = chat.rooms[index]
            .selection
            .delayed
            .iter()
            .map(|d| d.deadline.saturating_duration_since(now))
            .min()
            .unwrap_or(Duration::from_millis(250));
        ui.request_repaint_after(next.min(Duration::from_millis(250)));
        let mut cancel_local = None;
        let bg = ui.theme().muted;
        ui.row()
            .w_fill()
            .px(16)
            .py(4)
            .gap(8)
            .bg(bg)
            .items_center()
            .children(|ui| {
                for d in &chat.rooms[index].selection.delayed {
                    let secs = d.deadline.saturating_duration_since(now).as_secs().max(1);
                    ui.text(format!("延时撤回 ({secs}s): {}", d.preview))
                        .text_sm()
                        .muted();
                    if ui.button("取消").ghost().small().clicked() {
                        cancel_local = Some(d.local_id);
                    }
                }
            });
        if let Some(id) = cancel_local {
            chat.rooms[index]
                .selection
                .delayed
                .retain(|d| d.local_id != id);
        }
    }

    let room = &mut chat.rooms[index];
    if !room.selection.active() {
        return false;
    }

    let mut action = None;
    let surface = ui.theme().surface;
    let selected_count = room.selection.ids.len();
    let has_images = room
        .messages
        .iter()
        .any(|m| room.selection.selected(m.id) && m.images.iter().any(|p| p.bytes.is_some()));

    ui.key(("selection", room.id), |ui| {
        ui.row()
            .w_fill()
            .h(60)
            .px(12)
            .gap(6)
            .bg(surface)
            .items_center()
            .children(|ui| {
                ui.text(format!("已选 {selected_count} 条"))
                    .font_medium()
                    .w_fill()
                    .truncate();
                if ui
                    .button("复制所选")
                    .icon(IconName::Copy)
                    .primary()
                    .small()
                    .clicked()
                {
                    let text = room.selection.transcript(&room.messages);
                    if text.is_empty() {
                        ui.toast("所选消息已不可用").warning();
                    } else {
                        ui.copy_text(text);
                        ui.toast("已复制所选消息");
                    }
                    room.selection.ids.clear();
                }
                let fwd = ui.button("转发").outline().small().response();
                ui.dropdown_menu(&fwd).children(|ui| {
                    if ui.menu_item("逐条转发").icon(IconName::Share).clicked() {
                        action = Some(0);
                    }
                    if ui.menu_item("合并转发").icon(IconName::Files).clicked() {
                        action = Some(1);
                    }
                });
                let batch = ui
                    .button("更多")
                    .outline()
                    .small()
                    .icon(IconName::More)
                    .icon_only()
                    .tooltip("批量操作")
                    .response();
                ui.dropdown_menu(&batch).children(|ui| {
                    if has_images && ui.menu_item("批量保存图片").icon(IconName::Save).clicked()
                    {
                        action = Some(2);
                    }
                    if ui.menu_item("批量撤回").icon(IconName::Undo).clicked() {
                        action = Some(3);
                    }
                    if ui
                        .menu_item("批量删除")
                        .icon(IconName::Trash)
                        .danger()
                        .clicked()
                    {
                        action = Some(4);
                    }
                });
                if ui.button("取消多选").ghost().small().clicked() {
                    room.selection.ids.clear();
                }
            });
    });

    match action {
        Some(0) => {
            let ids = ordered_selected(&chat.rooms[index]);
            open_forward(chat, index, ids, false);
        }
        Some(1) => {
            let ids = ordered_selected(&chat.rooms[index]);
            open_forward(chat, index, ids, true);
        }
        Some(2) => {
            let rid = chat.rooms[index].id;
            chat.rooms[index].selection.save_batch_pending = true;
            ui.show_file_dialog(
                ("msg-ops-save-batch", rid),
                FileDialog::open_folder().title("选择批量保存图片的目录"),
            );
        }
        Some(3) => {
            chat.rooms[index].selection.dialog = Some(dialogs::ConfirmDialog {
                local: 0,
                kind: dialogs::ConfirmKind::RecallBatch,
                opening: true,
            });
        }
        Some(4) => {
            chat.rooms[index].selection.dialog = Some(dialogs::ConfirmDialog {
                local: 0,
                kind: dialogs::ConfirmKind::DeleteBatch,
                opening: true,
            });
        }
        _ => {}
    }

    if !chat.rooms[index].selection.active() {
        ui.request_repaint();
    }
    true
}

fn ordered_selected(room: &Room) -> Vec<u64> {
    room.messages
        .iter()
        .filter(|m| !m.system && !m.hidden && room.selection.selected(m.id))
        .map(|m| m.id)
        .collect()
}
