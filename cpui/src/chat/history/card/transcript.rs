//! 无气泡的聊天记录：两种排版共用引用、附件、正文和单条消息操作。

use cpui::{Color, IconName, Ui};

use crate::chat::history::card::{
    Action, Actions, content, game_badge, message_text, recall_label, show_feed_cover,
    struct_card_preview, timestamp,
};
use crate::preferences::{Density, Reading};

pub fn show(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    reading: Reading,
    joined: bool,
    width: f32,
) {
    let msg = actions.message;
    // 纯文本布局默认把自己说的话靠到右边，别人留在左边；关闭偏好后整行恢复左对齐。
    let right = msg.mine && !reading.left_align_self;
    if msg.recalled() {
        let (label, _) = ui
            .row()
            .w_fill()
            .when(right, |row| row.justify_end())
            .items_center()
            .gap(6)
            .children_with_response(|ui| {
                let ink = ui.theme().muted_foreground;
                ui.icon(IconName::Ban).size(15).text_color(ink);
                ui.text(recall_label(msg))
                    .text_color(ink)
                    .selectable()
                    .response()
            });
        actions.context(ui, &label, None);
        actions.more(ui);
        return;
    }
    if reading.density == Density::Qq2008 {
        ui.column()
            .w_fill()
            .gap(2)
            .when(right, |c| c.items_end())
            .children(|ui| {
                if !joined {
                    classic_header(ui, msg, right);
                }
                ui.column()
                    .w_fill()
                    .when(right, |c| c.pr(18))
                    .when(!right, |c| c.pl(18))
                    .when(right, |c| c.items_end())
                    .children(|ui| body(ui, actions, reading, right, true));
            });
    } else if right {
        // 镜像顺序：正文收成内容宽贴右，时间紧挨消息操作形成固定的右侧栏。
        body(ui, actions, reading, true, false);
        byline(ui, msg, joined, width, true);
        stamp(ui, msg, true);
    } else {
        stamp(ui, msg, false);
        byline(ui, msg, joined, width, false);
        body(ui, actions, reading, false, true);
    }
    actions.more(ui);
}

fn stamp(ui: &mut Ui<'_>, msg: &crate::model::Message, fixed: bool) {
    let stamp = ui
        .text(timestamp(msg))
        .text_size(12)
        .tabular_nums(true)
        .muted();
    // 右侧栏里的时间最后才缩小，消息再长也保持列宽。
    if fixed {
        stamp.layout_priority(1.0);
    }
}

/// 纯文本布局的发言人列：靠左时用固定窄列让正文对齐，靠右时收成内容宽，避免时间与昵称之间留白。
fn byline(ui: &mut Ui<'_>, msg: &crate::model::Message, joined: bool, width: f32, right: bool) {
    ui.column()
        .when(!right, |c| c.w((width * 0.18).clamp(48.0, 104.0)))
        .when(right && !joined, |c| c.min_w(22).max_w(104).items_end())
        .children(|ui| {
            if !joined {
                let ink = ui.theme().accent;
                ui.text(&msg.author)
                    .font_semibold()
                    .text_color(ink)
                    .truncate();
            }
        });
}

fn classic_header(ui: &mut Ui<'_>, msg: &crate::model::Message, right: bool) {
    // 经典记录用蓝、绿两色区分发言人；自己的消息默认贴右。深色下提高亮度。
    let ink = Color::hex(match (msg.mine, ui.theme().is_dark()) {
        (true, false) => 0x008040,
        (false, false) => 0x1645bc,
        (true, true) => 0x67d69a,
        (false, true) => 0x88b9ff,
    });
    let time = timestamp(msg);
    ui.row()
        .w_fill()
        .gap(10)
        .items_center()
        .when(right, |row| row.justify_end())
        .children(|ui| {
            ui.text(&msg.author).text_color(ink).truncate();
            ui.text(time)
                .text_color(ink)
                .tabular_nums(true)
                .layout_priority(1.0);
        });
}

fn body(ui: &mut Ui<'_>, actions: &mut Actions<'_>, reading: Reading, right: bool, fill: bool) {
    let msg = actions.message;
    let tr = crate::app::i18n::text(ui);
    let revealed = super::revealed_recall(msg);
    let ((), row) = ui
        .column()
        .gap(2)
        .when(revealed, |c| c.muted())
        .when(fill, |c| c.w_fill())
        .when(right, |c| c.items_end())
        .children_with_response(|ui| {
            if revealed {
                super::recall_marker(ui, msg);
            }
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
            show_feed_cover(ui, msg, actions.hide_images, reading.disable_links);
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
            } else {
                message_text(ui, actions, reading);
            }
        });
    actions.context(ui, &row, None);
}
