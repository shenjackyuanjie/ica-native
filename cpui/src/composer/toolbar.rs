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
    let is_group = room.group;
    let is_retry = room.draft.retry;
    let mut game_action: Option<u8> = None;
    let mut open_voice = false;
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
            if icon(ui, IconName::Paperclip, "添加文件").clicked() {
                attachment::choose(ui, id, false);
            }
            if icon(ui, IconName::Mic, "录制语音 · Ctrl+Shift+R").clicked() {
                open_voice = true;
            }
            if is_group && icon(ui, IconName::AtSign, "@ 群成员").clicked() {
                pick = true;
            }
            let games = icon(ui, IconName::Sparkle, "互动与卡片");
            ui.dropdown_menu(&games)
                .side(Side::Top)
                .align(Align::Start)
                .children(|ui| {
                    if ui
                        .menu_item("发送 JSON/XML 卡片")
                        .icon(IconName::Code)
                        .shortcut(cpui::Shortcut::command('j').shift())
                        .clicked()
                    {
                        game_action = Some(0);
                    }
                    ui.menu_separator();
                    if ui.menu_item("猜拳 · 石头").clicked() {
                        game_action = Some(13);
                    }
                    if ui.menu_item("猜拳 · 剪刀").clicked() {
                        game_action = Some(12);
                    }
                    if ui.menu_item("猜拳 · 布").clicked() {
                        game_action = Some(11);
                    }
                    ui.menu_separator();
                    if ui.menu_item("掷骰子（随机 1~6）").clicked() {
                        game_action = Some(20);
                    }
                    if ui.menu_item("窗口抖动").clicked() {
                        game_action = Some(30);
                    }
                });
            if let Some(bridge) = &mut chat.bridge {
                focus = bridge.outbox(ui, room);
            }
            ui.spacer();
            let hint = if is_retry {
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

    if open_voice {
        crate::voice::open_recorder(chat, index);
    }
    if let Some(act) = game_action {
        match act {
            0 => crate::message_ops::open_raw_card(chat, index),
            11..=13 => crate::message_ops::send_rps(ui, chat, index, act - 10),
            20 => {
                let val = ((std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .subsec_nanos()
                    % 6)
                    + 1) as u8;
                crate::message_ops::send_dice(ui, chat, index, val);
            }
            30 => crate::message_ops::send_shake(ui, chat, index),
            _ => {}
        }
    }

    chat.send_key = mode;
    if pick {
        mentions::open(ui, chat, index);
    }
    let picking = ui.is_dialog_open(face_key) || ui.is_dialog_open(("mention", id));
    focus |= mentions::show(ui, chat, index, &editor);
    let account = chat.rooms[index].account;
    let online_uid = (chat.bridge.is_some())
        .then(|| chat.account_uid(account))
        .flatten();
    let (closed, pending_cmd) = faces::show(
        ui,
        face_key,
        account,
        online_uid,
        &mut chat.favorites,
        &mut chat.rooms[index].draft,
        &editor,
    );
    focus |= closed;
    if let Some((uid, cmd)) = pending_cmd {
        chat.send_command(uid, cmd);
    }
    chat.rooms[index].draft.picking = picking && !focus;
    (send && !picking, focus)
}
