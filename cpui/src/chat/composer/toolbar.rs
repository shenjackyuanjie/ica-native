//! 输入区工具条：发送键、表情与附件入口，以及工具按钮的统一外观。

use crate::chat::composer::{Chat, SendKey, attachment, faces, mentions};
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

pub fn show(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    editor: Response,
) -> (bool, bool, bool) {
    let tr = crate::app::i18n::text(ui);
    let room = &mut chat.rooms[index];
    let id = room.id;
    let face_key = ("faces", id);
    let ready = room.draft.sendable()
        && chat
            .bridge
            .as_ref()
            .is_none_or(|bridge| bridge.can_dispatch(room));
    let mut send = false;
    let mut mode = chat.send_key;
    let mut focus = false;
    let mut pick = false;
    let mut mention_from_at = false;
    if editor.focused() && ui.window_focused() && !room.draft.composing && !room.draft.picking {
        let shortcut = |c| ui.shortcut_pressed(cpui::Shortcut::new(c).ctrl());
        let trigger = editor.changed() && !editor.pasted() && ui.input().text == "@";
        mention_from_at = trigger;
        pick = room.group && (trigger || shortcut('n') || shortcut('m'));
        if shortcut('e') {
            ui.open_dialog(face_key);
        }
    }
    let is_group = room.group;
    let is_retry = room.draft.retry;
    let mut game_action: Option<u8> = None;
    let mut open_voice = false;
    let mut menu_open = false;
    ui.row()
        .w_fill()
        .h(34)
        .gap(3)
        .items_center()
        .children(|ui| {
            let width = ui.available_width();
            if icon(ui, IconName::Smile, tr.composer_insert_face).clicked() {
                ui.open_dialog(face_key);
            }
            if icon(ui, IconName::Image, tr.composer_add_image).clicked() {
                attachment::choose(ui, id, true);
            }
            if icon(ui, IconName::Paperclip, tr.composer_add_file).clicked() {
                attachment::choose(ui, id, false);
            }
            if icon(ui, IconName::Mic, tr.composer_record_voice).clicked() {
                open_voice = true;
            }
            if is_group && icon(ui, IconName::AtSign, tr.composer_mention).clicked() {
                pick = true;
            }
            let games = icon(ui, IconName::Sparkle, tr.composer_games);
            menu_open |= ui
                .dropdown_menu(&games)
                .side(Side::Top)
                .align(Align::Start)
                .children(|ui| {
                    if ui
                        .menu_item(tr.composer_send_card)
                        .icon(IconName::Code)
                        .shortcut(cpui::Shortcut::command('j').shift())
                        .clicked()
                    {
                        game_action = Some(0);
                    }
                    ui.menu_separator();
                    if ui.menu_item(tr.composer_rps_rock).clicked() {
                        game_action = Some(13);
                    }
                    if ui.menu_item(tr.composer_rps_scissors).clicked() {
                        game_action = Some(12);
                    }
                    if ui.menu_item(tr.composer_rps_paper).clicked() {
                        game_action = Some(11);
                    }
                    ui.menu_separator();
                    if ui.menu_item(tr.composer_dice).clicked() {
                        game_action = Some(20);
                    }
                    if ui.menu_item(tr.composer_shake).clicked() {
                        game_action = Some(30);
                    }
                })
                .is_some();
            if let Some(bridge) = &mut chat.bridge {
                focus = bridge.outbox(ui, room);
            }
            ui.spacer();
            let hint = if is_retry {
                tr.composer_retry
            } else {
                match mode {
                    SendKey::Enter => tr.composer_hint_enter,
                    SendKey::CtrlEnter => tr.composer_hint_ctrl_enter,
                    SendKey::ShiftEnter => tr.composer_hint_shift_enter,
                }
            };
            if width >= 600.0 {
                ui.text(hint).text_sm().muted();
            }
            send = ui
                .button(tr.composer_send)
                .icon(IconName::Send)
                .primary()
                .aria_label(tr.composer_send_aria)
                .disabled(!ready)
                .tooltip(hint)
                .clicked();
            let trigger = icon(ui, IconName::ChevronDown, tr.send_shortcut);
            menu_open |= ui
                .dropdown_menu(&trigger)
                .side(Side::Top)
                .align(Align::End)
                .children(|ui| {
                    ui.menu_label(tr.send_shortcut);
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
                })
                .is_some();
        });

    if open_voice && let Err(error) = crate::media::voice::open_recorder(chat, index) {
        ui.toast(error).warning();
    }
    if let Some(act) = game_action {
        match act {
            0 => crate::chat::message_ops::open_raw_card(chat, index),
            11..=13 => crate::chat::message_ops::send_rps(ui, chat, index, act - 10),
            20 => {
                let val = ((std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .subsec_nanos()
                    % 6)
                    + 1) as u8;
                crate::chat::message_ops::send_dice(ui, chat, index, val);
            }
            30 => crate::chat::message_ops::send_shake(ui, chat, index),
            _ => {}
        }
    }

    chat.send_key = mode;
    if pick {
        mentions::open(ui, chat, index, mention_from_at);
    }
    let picking = ui.is_dialog_open(face_key) || ui.is_dialog_open(("mention", id));
    focus |= mentions::show(ui, chat, index, &editor);
    let account = chat.rooms[index].account;
    let online_uid = (chat.bridge.is_some())
        .then(|| chat.account_uid(account))
        .flatten();
    // 本地贴图排序与面板布局跟随阅读设置（含未保存的预览），与历史列表的展示偏好一致。
    let reading = chat.preferences.reading();
    chat.favorites.stickers.sync_supported = chat
        .bridge
        .as_ref()
        .is_some_and(|bridge| bridge.capabilities(account).sticker_sync);
    chat.favorites.stickers.sticker_sort = reading.sticker_sort;
    chat.favorites.sticker_panel = reading.sticker_panel;
    chat.favorites.super_face = !reading.disable_super_face;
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
    if let Some((_, cmd)) = pending_cmd {
        let _ = chat.dispatch_account(account, cmd);
    }
    chat.rooms[index].draft.picking = picking && !focus;
    (send && !picking, focus, menu_open)
}
