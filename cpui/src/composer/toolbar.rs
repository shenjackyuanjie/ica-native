use super::{Chat, SendKey, attachment, faces, mentions};
use cpui::{Align, IconName, Response, Side, Ui};

pub fn icon(ui: &mut Ui<'_>, symbol: IconName, name: &str) -> Response {
    ui.button(name)
        .ghost()
        .small()
        .icon(symbol)
        .icon_only()
        .aria_label(name)
        .tooltip(name)
        .response()
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, editor: Response) -> (bool, bool) {
    let room = &mut chat.rooms[index];
    let offline = chat.bridge.is_none();
    let id = room.id;
    let face_key = ("faces", id);
    let ready = room.draft.sendable();
    let mut send = false;
    let mut mode = chat.send_key;
    let mut focus = false;
    let mut pick = false;
    if editor.focused() && ui.window_focused() && !room.draft.composing && !room.draft.picking {
        let shortcut = |c| ui.shortcut_pressed(cpui::Shortcut::new(c).ctrl());
        let trigger = editor.changed() && !editor.pasted() && ui.input().text == "@";
        pick = room.group && (trigger || shortcut('n') || shortcut('m'));
        if shortcut('e') {
            ui.open_dialog(face_key);
        }
    }
    ui.row()
        .w_fill()
        .h(34)
        .gap(3)
        .items_center()
        .children(|ui| {
            let width = ui.available_width();
            if icon(ui, IconName::Smile, "插入表情").clicked() {
                ui.open_dialog(face_key);
            }
            if icon(ui, IconName::Image, "添加图片").clicked() {
                attachment::choose(ui, id, true);
            }
            if offline && icon(ui, IconName::Paperclip, "添加文件（离线演示）").clicked()
            {
                attachment::choose(ui, id, false);
            }
            if room.group && icon(ui, IconName::AtSign, "@ 群成员").clicked() {
                pick = true;
            }
            if let Some(bridge) = &mut chat.bridge {
                focus = bridge.outbox(ui, room);
            }
            ui.spacer();
            let hint = if room.draft.retry {
                "点击重试"
            } else {
                match mode {
                    SendKey::Enter => "Enter 发送   ·   Shift + Enter 换行",
                    SendKey::CtrlEnter => "Ctrl + Enter 发送   ·   Enter 换行",
                    SendKey::ShiftEnter => "Shift + Enter 发送   ·   Enter 换行",
                }
            };
            if width >= 600.0 {
                ui.text(hint).text_sm().muted();
            }
            send = ui
                .button("发送")
                .icon(IconName::Send)
                .primary()
                .aria_label("发送消息")
                .disabled(!ready)
                .tooltip(hint)
                .clicked();
            let trigger = icon(ui, IconName::ChevronDown, "发送快捷键");
            ui.dropdown_menu(&trigger)
                .side(Side::Top)
                .align(Align::End)
                .children(|ui| {
                    ui.menu_label("发送快捷键");
                    for (key, label) in [
                        (SendKey::Enter, "Enter"),
                        (SendKey::CtrlEnter, "Ctrl + Enter"),
                        (SendKey::ShiftEnter, "Shift + Enter"),
                    ] {
                        if ui.menu_item(label).checked(mode == key).clicked() {
                            mode = key;
                            ui.focus(&editor);
                        }
                    }
                });
        });

    chat.send_key = mode;
    if pick {
        mentions::open(ui, chat, index);
    }
    let picking = ui.is_dialog_open(face_key) || ui.is_dialog_open(("mention", id));
    focus |= mentions::show(ui, chat, index, &editor);
    let room = &mut chat.rooms[index];
    focus |= faces::show(
        ui,
        face_key,
        room.account,
        &mut chat.favorites,
        &mut room.draft,
        &editor,
    );
    room.draft.picking = picking && !focus;
    (send && !picking, focus)
}
