//! 输入区工具条：发送键、表情与附件入口，以及工具按钮的统一外观。

use crate::chat::composer::{Chat, SendKey, attachment, mentions};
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
    let demo = chat.is_demo();
    let room = &mut chat.rooms[index];
    let id = room.id;
    let window = ui.window();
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
    let mut toggle_faces = false;
    if editor.focused() && ui.window_focused() && !room.draft.composing && !room.draft.picking {
        let shortcut = |c| ui.shortcut_pressed(cpui::Shortcut::new(c).ctrl());
        // 与 Electron 一样看编辑后光标前的字符；删除错字退回 @ 时也能打开。
        let trigger = editor.changed()
            && !editor.pasted()
            && ui.text_selection(&editor).is_some_and(|s| {
                s.range().is_empty()
                    && s.caret
                        .checked_sub(1)
                        .is_some_and(|i| room.draft.text.as_bytes().get(i) == Some(&b'@'))
            });
        mention_from_at = trigger;
        pick = room.group && (trigger || shortcut('n') || shortcut('m'));
        if shortcut('e') {
            toggle_faces = true;
        }
    }
    let faces_open = chat.favorites.is_open(window);
    let is_group = room.group;
    let is_retry = room.draft.retry;
    let mut game_action: Option<u8> = None;
    let mut open_voice = false;
    let mut add_demo_images = false;
    let mut menu_open = false;
    ui.row()
        .w_fill()
        .h(34)
        .gap(3)
        .items_center()
        .children(|ui| {
            let width = ui.available_width();
            let face_btn = ui
                .button(tr.composer_insert_face)
                .when(faces_open, |b| b.primary())
                .when(!faces_open, |b| b.ghost())
                .small()
                .icon(IconName::Smile)
                .icon_only()
                .aria_label(tr.composer_insert_face)
                .tooltip(tr.composer_insert_face);
            if face_btn.clicked() {
                toggle_faces = true;
            }
            let images = icon(ui, IconName::Image, tr.composer_add_image);
            if demo {
                menu_open |= ui
                    .dropdown_menu(&images)
                    .side(Side::Top)
                    .align(Align::Start)
                    .children(|ui| {
                        if ui.menu_item("选择本地图片…").clicked() {
                            attachment::choose(ui, id, attachment::Selection::Pictures);
                        }
                        add_demo_images = ui.menu_item("添加三张演示图片").clicked();
                    })
                    .is_some();
            } else if images.clicked() {
                attachment::choose(ui, id, attachment::Selection::Pictures);
            }
            let files = icon(ui, IconName::Paperclip, tr.composer_add_file);
            menu_open |= ui
                .dropdown_menu(&files)
                .side(Side::Top)
                .align(Align::Start)
                .children(|ui| {
                    if ui.menu_item(attachment::AUTO_LABEL).clicked() {
                        attachment::choose(ui, id, attachment::Selection::Auto);
                    }
                    if ui.menu_item(attachment::FILE_LABEL).clicked() {
                        attachment::choose(ui, id, attachment::Selection::File);
                    }
                })
                .is_some();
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
                    if ui.menu_item(tr.composer_superface_rps).clicked() {
                        game_action = Some(40);
                    }
                    if ui.menu_item(tr.composer_superface_dice).clicked() {
                        game_action = Some(41);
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

    if add_demo_images {
        let result = room.draft.attachments.append_demo_images();
        room.draft.attached(ui, result);
        focus = true;
        ui.request_repaint();
    }
    if open_voice {
        match crate::media::voice::open_recorder(chat, index) {
            Ok(()) => ui.request_repaint(),
            Err(error) => {
                ui.toast(error).warning();
            }
        }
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
            40 => crate::chat::message_ops::send_superface(
                ui,
                chat,
                index,
                114,
                tr.composer_superface_rps,
            ),
            41 => crate::chat::message_ops::send_superface(
                ui,
                chat,
                index,
                358,
                tr.composer_superface_dice,
            ),
            30 => crate::chat::message_ops::send_shake(ui, chat, index),
            _ => {}
        }
    }

    chat.send_key = mode;
    if toggle_faces {
        chat.favorites.toggle_open(window);
    }
    if pick {
        mentions::open(ui, chat, index, mention_from_at);
    }
    let picking = mentions::show(ui, chat, index, &editor);
    let account = chat.rooms[index].account;
    // 本地贴图排序与面板布局跟随阅读设置（含未保存的预览），与历史列表的展示偏好一致。
    let reading = chat.preferences.reading();
    chat.favorites.stickers.sync_supported = chat
        .bridge
        .as_ref()
        .is_some_and(|bridge| bridge.capabilities(account).sticker_sync);
    chat.favorites.stickers.sticker_sort = reading.sticker_sort;
    chat.favorites.sticker_panel = reading.sticker_panel;
    chat.favorites.super_face = !reading.disable_super_face;
    chat.rooms[index].draft.picking = picking && !focus;
    (send && !picking, focus, menu_open)
}
