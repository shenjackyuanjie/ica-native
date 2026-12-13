//! 无气泡的聊天记录：两种排版共用引用、附件、正文和单条消息操作。

use chrono::{DateTime, Local};
use cpui::{Color, Ui};

use super::{Action, Actions, content, game_badge, message_text, struct_card_preview, timestamp};
use crate::preferences::{Density, Reading};

pub fn show(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    reading: Reading,
    joined: bool,
    width: f32,
) {
    let msg = actions.message;
    if reading.density == Density::Qq2008 {
        ui.column().w_fill().gap(2).children(|ui| {
            if !joined {
                classic_header(ui, msg);
            }
            ui.column()
                .w_fill()
                .pl(18)
                .children(|ui| body(ui, actions, reading));
        });
    } else {
        ui.text(&msg.time)
            .text_size(12)
            .tabular_nums(true)
            .muted()
            .tooltip(timestamp(msg));
        ui.column()
            .w((width * 0.18).clamp(48.0, 104.0))
            .children(|ui| {
                if !joined {
                    let ink = ui.theme().accent;
                    ui.text(&msg.author)
                        .font_semibold()
                        .text_color(ink)
                        .truncate()
                        .tooltip(&msg.author);
                }
            });
        body(ui, actions, reading);
    }
    actions.more(ui);
}

fn classic_header(ui: &mut Ui<'_>, msg: &crate::model::Message) {
    // 经典记录中双方都靠左，用蓝、绿两色区分发言人。深色下提高亮度。
    let ink = Color::hex(match (msg.mine, ui.theme().is_dark()) {
        (true, false) => 0x008040,
        (false, false) => 0x1645bc,
        (true, true) => 0x67d69a,
        (false, true) => 0x88b9ff,
    });
    let time = DateTime::from_timestamp_millis(msg.timestamp_ms)
        .filter(|_| msg.timestamp_ms > 0)
        .map(|t| t.with_timezone(&Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|| msg.time.clone());
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        ui.text(&msg.author)
            .text_color(ink)
            .truncate()
            .tooltip(&msg.author);
        ui.text(time)
            .text_color(ink)
            .tabular_nums(true)
            .layout_priority(1.0)
            .tooltip(timestamp(msg));
    });
}

fn body(ui: &mut Ui<'_>, actions: &mut Actions<'_>, reading: Reading) {
    let msg = actions.message;
    let tr = crate::i18n::text(ui);
    let (_, row) = ui.column().w_fill().gap(2).children_with_response(|ui| {
        if let Some(quote) = &msg.quote {
            let target = ui
                .text(format_args!("↳ {}", content::readable(quote)))
                .muted()
                .text_sm()
                .truncate()
                .response();
            if msg.quote_id.as_deref().is_some_and(|id| !id.is_empty()) && target.clicked() {
                actions.pending = Some(Action::LocateQuote);
            }
        }
        if !msg.images.is_empty() {
            ui.text(format_args!("[{} × {}]", tr.plain_image, msg.images.len()))
                .text_sm()
                .muted();
        }
        for (slot, file) in msg.downloads.iter().enumerate() {
            let name = file.name.as_deref().unwrap_or(tr.plain_file);
            if ui
                .button(format_args!("↓ {name}"))
                .small()
                .ghost()
                .clicked()
            {
                actions.pending = Some(Action::SaveFileAs(slot));
            }
        }
        if msg.downloads.is_empty()
            && let Some(name) = &msg.file
        {
            ui.text(format_args!("[{}] {name}", tr.plain_file))
                .text_sm()
                .muted();
        }
        if msg.forward.is_some() && ui.button(tr.plain_forward).small().ghost().clicked() {
            actions.pending = Some(Action::OpenForward);
        }
        if msg.text.is_empty() {
            if let Some(title) = msg
                .code
                .as_ref()
                .and_then(struct_card_preview)
                .map(|c| c.0)
                .or_else(|| game_badge(msg))
            {
                ui.text(title).selectable();
            }
        } else if msg.forward.is_none() || msg.text.trim() != "[合并转发]" {
            message_text(ui, actions, reading);
        }
    });
    actions.context(ui, &row, None);
}
