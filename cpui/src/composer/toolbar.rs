use super::{Room, SendKey, attachment};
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

fn insert(ui: &mut Ui<'_>, editor: Response, text: &str) {
    if let Some(selection) = ui.text_selection(&editor) {
        ui.replace_text(&editor, selection.range(), text);
        ui.focus(&editor);
    }
}

fn symbols(ui: &mut Ui<'_>, editor: Response) {
    let trigger = icon(ui, IconName::Smile, "插入表情");
    ui.popover(&trigger).side(Side::Top).children(|ui| {
        for row in [
            ["😀", "😂", "🥰", "😎", "🤔"],
            ["👍", "🙏", "🎉", "❤️", "☕"],
        ] {
            ui.row().gap(2).children(|ui| {
                for emoji in row {
                    if ui.button(emoji).w(36).ghost().clicked() {
                        ui.close_popover();
                        insert(ui, editor, emoji);
                    }
                }
            });
        }
    });
}

fn mention(ui: &mut Ui<'_>, room: &Room, editor: Response) {
    let trigger = icon(ui, IconName::AtSign, "插入成员昵称");
    ui.dropdown_menu(&trigger).side(Side::Top).children(|ui| {
        ui.menu_label("最近发言 · 仅插入文本");
        let mut names = Vec::new();
        for message in room.messages.iter().rev().take(100) {
            let name = message.author.as_str();
            if message.system || message.mine || name.is_empty() || names.contains(&name) {
                continue;
            }
            names.push(name);
            if ui.menu_item(name).clicked() {
                insert(ui, editor, &format!("@{name} "));
            }
            if names.len() == 6 {
                break;
            }
        }
        if names.is_empty() {
            ui.menu_item("暂无最近发言").disabled(true);
        }
    });
}

pub fn show(
    ui: &mut Ui<'_>,
    room: &Room,
    offline: bool,
    send_key: &mut SendKey,
    editor: Response,
) -> bool {
    let ready = room.draft.sendable();
    let mut send = false;
    let mut mode = *send_key;
    ui.row()
        .w_fill()
        .h(34)
        .gap(3)
        .items_center()
        .children(|ui| {
            let width = ui.available_width();
            symbols(ui, editor);
            if icon(ui, IconName::Image, "添加图片").clicked() {
                attachment::choose(ui, room.id, true);
            }
            if offline && icon(ui, IconName::Paperclip, "添加文件（离线演示）").clicked()
            {
                attachment::choose(ui, room.id, false);
            }
            if room.group && width >= 275.0 {
                mention(ui, room, editor);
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
            if width >= 502.0 {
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
    *send_key = mode;
    send
}
