//! 无气泡的聊天记录：两种排版共用引用、附件、正文和单条消息操作。

use cpui::{Color, Font, IconName, Ui};

use crate::chat::history::card::{
    Action, Actions, content, game_badge, message_text, quote_image, recall_label, show_feed_cover,
    show_images, struct_card_preview, timestamp,
};
use crate::chat::history::media::{MIN_DOUBLE_GRID_WIDTH, MIN_TILE_WIDTH, Photo};
use crate::preferences::{Density, Reading};

pub fn show(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    reading: Reading,
    joined: bool,
    (width, inset): (f32, f32),
    photo: Option<Photo<'_>>,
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
                    .when(actions.body_interactive(), |text| text.selectable())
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
                    .children(|ui| {
                        body(
                            ui,
                            actions,
                            reading,
                            right,
                            true,
                            (width - 2.0 * inset - 18.0).max(1.0),
                            photo,
                        );
                    });
            });
    } else {
        let has_media = !actions.hide_images
            && (!msg.images.is_empty() || photo.as_ref().is_some_and(|p| p.quote_source.is_some()));
        let needs_width = has_media || msg.forward.is_some() || msg.markdown;
        let (media_width, stacked_width) = if needs_width {
            let theme = ui.theme();
            let time_width = ui
                .font_system()
                .measure(Font::ui(theme.text_size(12.0)), &timestamp(msg));
            let author_width = if right && joined {
                0.0
            } else {
                byline_width(width)
            };
            // 窄窗及多选仍要为图片保留可读的空间；不足时把发言人和时间单独排一行。
            let stacked = (width - 2.0 * inset - 14.0 - 42.0 * theme.text_scale).max(1.0);
            (
                (stacked - time_width.ceil() - author_width - 7.0).max(1.0),
                stacked,
            )
        } else {
            (0.0, 0.0)
        };
        let min_inline = if msg.images.len() > 1 {
            MIN_DOUBLE_GRID_WIDTH
        } else if msg.forward.is_some() {
            160.0
        } else {
            MIN_TILE_WIDTH
        };
        if needs_width && media_width < min_inline {
            ui.column().w_fill().gap(2).children(|ui| {
                if !joined {
                    ui.row()
                        .w_fill()
                        .gap(7)
                        .when(right, |row| row.justify_end())
                        .children(|ui| {
                            if right {
                                byline(ui, msg, false, width, true);
                                stamp(ui, msg, true);
                            } else {
                                stamp(ui, msg, false);
                                byline(ui, msg, false, width, false);
                            }
                        });
                }
                body(ui, actions, reading, right, true, stacked_width, photo);
            });
        } else if right {
            // 镜像顺序：正文收成内容宽贴右，时间紧挨消息操作形成固定的右侧栏。
            body(ui, actions, reading, true, false, media_width, photo);
            byline(ui, msg, joined, width, true);
            stamp(ui, msg, true);
        } else {
            stamp(ui, msg, false);
            byline(ui, msg, joined, width, false);
            body(ui, actions, reading, false, true, media_width, photo);
        }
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
        .when(!right, |c| c.w(byline_width(width)))
        .when(right && !joined, |c| {
            c.min_w(22).max_w(byline_width(width)).items_end()
        })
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

fn byline_width(width: f32) -> f32 {
    (width * 0.18).clamp(48.0, 104.0)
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

fn body(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    reading: Reading,
    right: bool,
    fill: bool,
    media_width: f32,
    mut photo: Option<Photo<'_>>,
) {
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
                let label = format!("↳ {}", content::readable(quote));
                if msg.quote_id.as_deref().is_some_and(|id| !id.is_empty()) && !actions.preview {
                    let clicked = ui
                        .rich_text(|text| {
                            text.link(&label, ()).muted();
                        })
                        .text_sm()
                        .truncate()
                        .clicked_key();
                    if actions.body_interactive() && clicked.is_some() {
                        actions.pending = Some(Action::LocateQuote);
                    }
                } else {
                    ui.text(&label).muted().text_sm().truncate();
                }
                if !actions.hide_images
                    && let Some(photo) = &mut photo
                    && let Some(source) = photo.quote_source
                    && let Some((slot, image)) = quote_image(photo)
                {
                    photo.show_quote(ui, source, slot, &image, (media_width.min(70.0), 60.0));
                }
            }
            let mut mixed = false;
            if actions.hide_images && !msg.images.is_empty() {
                ui.text(format_args!("[{} × {}]", tr.plain_image, msg.images.len()))
                    .text_sm()
                    .muted();
            } else if let Some(photo) = photo {
                mixed = show_images(ui, actions, reading, media_width, photo);
            }
            for (slot, file) in msg.downloads.iter().enumerate() {
                let name = file.name.as_deref().unwrap_or(tr.plain_file);
                if ui
                    .button(format_args!("↓ {name}"))
                    .small()
                    .ghost()
                    .disabled(!actions.body_interactive())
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
            if let Some(forward) = &msg.forward
                && forward.show_plain(ui, media_width, actions.body_interactive(), |ui, target| {
                    actions.context(ui, target, None);
                })
            {
                actions.pending = Some(Action::OpenForward);
            }
            show_feed_cover(ui, actions, reading.disable_links);
            if msg.text.is_empty() {
                if msg.forward.is_none()
                    && let Some(title) = msg
                        .code
                        .as_ref()
                        .and_then(struct_card_preview)
                        .map(|c| c.0)
                        .or_else(|| game_badge(msg))
                {
                    ui.text(title)
                        .when(actions.body_interactive(), |text| text.selectable());
                }
            } else if !mixed {
                let width = if msg.markdown {
                    media_width
                } else {
                    f32::INFINITY
                };
                message_text(ui, actions, reading, width);
            }
        });
    actions.context(ui, &row, None);
}
