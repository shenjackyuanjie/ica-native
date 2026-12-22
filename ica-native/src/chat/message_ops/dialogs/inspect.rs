//! 源码查看与表情回应选择。

use cpui::{IconName, Ui};

use crate::chat::message_ops::dialogs::{QUICK_REACTIONS, REACTION_DIALOG, SOURCE_DIALOG};
use crate::chat::message_ops::toggle_reaction;
use crate::model::Chat;

pub fn show_source(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.source.take() else {
        if ui.is_dialog_open(SOURCE_DIALOG) {
            ui.close_dialog(SOURCE_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(SOURCE_DIALOG);
    }
    let mut close = false;
    ui.dialog(SOURCE_DIALOG).title(&dlg.title).children(|ui| {
        ui.column().w(460).h(360).gap(10).children(|ui| {
            ui.scroll().fill().children(|ui| {
                ui.text(&dlg.body).text_sm().selectable();
            });
            ui.row().w_fill().gap(8).children(|ui| {
                if ui
                    .button("复制源码")
                    .outline()
                    .icon(IconName::Copy)
                    .clicked()
                {
                    ui.copy_text(&dlg.body);
                    ui.toast("已复制源码");
                }
                ui.spacer();
                if ui.button("关闭").primary().clicked() {
                    close = true;
                }
            });
        });
    });
    if close || !ui.is_dialog_open(SOURCE_DIALOG) {
        ui.close_dialog(SOURCE_DIALOG);
        return;
    }
    chat.rooms[index].selection.source = Some(dlg);
}

pub fn show_reaction(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.reaction.take() else {
        if ui.is_dialog_open(REACTION_DIALOG) {
            ui.close_dialog(REACTION_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(REACTION_DIALOG);
    }
    let mut picked: Option<(&str, u8)> = None;
    let mut close = false;
    ui.dialog(REACTION_DIALOG)
        .title("选择表情回应")
        .children(|ui| {
            ui.column().w(340).gap(10).children(|ui| {
                ui.flow().w_fill().gap(6).children(|ui| {
                    for &(id, kind, emoji, tip) in QUICK_REACTIONS {
                        if ui.button(emoji).outline().tooltip(tip).clicked() {
                            picked = Some((id, kind));
                        }
                    }
                });
                ui.row().w_fill().children(|ui| {
                    ui.spacer();
                    if ui.button("取消").ghost().clicked() {
                        close = true;
                    }
                });
            });
        });
    if let Some((id, kind)) = picked {
        toggle_reaction(ui, chat, index, dlg.local_id, id, kind);
        ui.close_dialog(REACTION_DIALOG);
        return;
    }
    if close || !ui.is_dialog_open(REACTION_DIALOG) {
        ui.close_dialog(REACTION_DIALOG);
        return;
    }
    chat.rooms[index].selection.reaction = Some(dlg);
}
