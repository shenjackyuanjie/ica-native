//! 多选工具条、消息操作弹窗与延时撤回提示的统一入口。

use std::time::{Duration, Instant};

use cpui::{Shortcut, Ui};

use crate::app::windows;
use crate::chat::message_ops::{
    Selection, dialogs, repeat,
    share::{open_forward, open_forward_anonymous, open_raw_card},
    tick,
};
use crate::{media::original_save::batch, model::Chat};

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

    let room = &chat.rooms[index];
    if !room.selection.active() {
        return false;
    }

    let selected = room.selection.ordered(room);
    let writable = !chat.is_read_only();
    let can_save = room.messages.iter().any(|message| {
        room.selection.selected(message.id)
            && Selection::selectable(message)
            && message.images.iter().any(batch::can_save)
    });
    let can_send = writable && !selected.is_empty();
    let can_repeat = can_send
        && !room.selection.repeating_batch()
        && room
            .messages
            .iter()
            .any(|msg| room.selection.selected(msg.id) && repeat::can_batch(msg));
    let actions = [
        (BatchAction::Forward, "逐条转发", can_send),
        (BatchAction::Merge, "合并转发", can_send),
        // 即使没有可撤回的消息，也可打开窗口查看实际数量与不可用提示。
        (BatchAction::Recall, "批量撤回", writable),
        (BatchAction::Delete, "批量删除", can_send),
        (BatchAction::Save, "批量存图", can_save),
        (BatchAction::Repeat, "+1", can_repeat),
    ];

    let mut action = None;
    let surface = ui.theme().surface;
    ui.key(("selection", room.id), |ui| {
        ui.column()
            .w_fill()
            .px(12)
            .py(6)
            .gap(4)
            .bg(surface)
            .children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(format!("已选 {} 条", selected.len()))
                        .font_medium()
                        .w_fill()
                        .truncate();
                    if ui.button("复制所选").ghost().small().clicked() {
                        action = Some(BatchAction::Copy);
                    }
                    if ui.button("取消多选").ghost().small().clicked() {
                        action = Some(BatchAction::Cancel);
                    }
                });
                let columns = ((ui.available_width() + 6.0) / 92.0) as usize;
                for row in actions.chunks(columns.clamp(1, actions.len())) {
                    ui.row().w_fill().gap(6).children(|ui| {
                        for &(kind, label, enabled) in row {
                            let button = ui.button(label).outline().small().disabled(!enabled);
                            let button = match kind {
                                BatchAction::Forward | BatchAction::Merge => button.primary(),
                                BatchAction::Delete => button.danger(),
                                _ => button,
                            };
                            let response = button.response();
                            if response.clicked() {
                                action = Some(kind);
                            }
                            if enabled && kind == BatchAction::Merge {
                                ui.context_menu(&response).children(|ui| {
                                    if ui.menu_item("合并转发（隐藏发送者）").clicked() {
                                        action = Some(BatchAction::Anonymous);
                                    }
                                });
                            }
                        }
                    });
                }
            });
    });

    match action {
        Some(BatchAction::Forward) => open_forward(chat, index, selected, false),
        Some(BatchAction::Merge) => open_forward(chat, index, selected, true),
        Some(BatchAction::Anonymous) => open_forward_anonymous(chat, index, selected),
        Some(BatchAction::Save) => batch::choose(ui, chat, index),
        Some(BatchAction::Recall | BatchAction::Delete) => {
            chat.rooms[index].selection.dialog = Some(dialogs::ConfirmDialog {
                local: 0,
                kind: if action == Some(BatchAction::Recall) {
                    dialogs::ConfirmKind::RecallBatch
                } else {
                    dialogs::ConfirmKind::DeleteBatch
                },
                opening: true,
            });
        }
        Some(BatchAction::Repeat) => repeat::begin_batch(ui, chat, index, selected),
        Some(BatchAction::Copy) => {
            let room = &mut chat.rooms[index];
            let text = room.selection.transcript(&room.messages);
            if text.is_empty() {
                ui.toast("所选消息已不可用").warning();
            } else {
                ui.copy_text(text);
                ui.toast("已复制所选消息");
            }
            room.selection.ids.clear();
        }
        Some(BatchAction::Cancel) => chat.rooms[index].selection.ids.clear(),
        None => {}
    }
    if !chat.rooms[index].selection.active() {
        ui.request_repaint();
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchAction {
    Forward,
    Merge,
    Anonymous,
    Recall,
    Delete,
    Save,
    Repeat,
    Copy,
    Cancel,
}
