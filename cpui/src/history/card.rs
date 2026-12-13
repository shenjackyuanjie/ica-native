use cpui::{Color, IconName, Ui};

use super::media::{self, Photo};
use crate::{message_ops::Selection, model::Message, shell::avatar};

/// 返回用户是否请求回复；在列表结束后才切换编辑器状态。
pub fn show(
    ui: &mut Ui<'_>,
    message: &Message,
    width: f32,
    photo: Photo<'_>,
    selection: &mut Selection,
) -> bool {
    if message.system {
        ui.row()
            .w_fill()
            .px(20)
            .py(10)
            .justify_center()
            .children(|ui| {
                ui.text(&message.text).muted().text_sm().selectable();
            });
        return false;
    }

    let width = if selection.active() {
        width - 44.0
    } else {
        width
    };
    let compact = width < 480.0;
    let inset = if compact { 10.0 } else { 22.0 };
    let size = if compact { 30.0 } else { 36.0 };
    let cap = (width - 2.0 * inset - size - 12.0)
        .min(width * 0.78)
        .clamp(80.0, 640.0);
    let mine = message.mine;
    let mut reply = false;
    ui.row()
        .w_fill()
        .px(inset)
        .py(8)
        .gap(10)
        .items_start()
        .when(mine, |row| row.justify_end())
        .children(|ui| {
            selection.checkbox(ui, message);
            if !mine {
                avatar(ui, &message.avatar, message.color, size);
            }
            ui.column()
                .max_w(cap)
                .gap(3)
                .when(mine, |c| c.items_end())
                .children(|ui| {
                    ui.row().max_w(cap).items_center().gap(8).children(|ui| {
                        if mine {
                            reply |= more(ui, message, selection);
                        }
                        if !mine {
                            ui.column().max_w((cap - 94.0).max(32.0)).children(|ui| {
                                ui.text(&message.author)
                                    .text_size(13)
                                    .font_semibold()
                                    .truncate();
                            });
                        }
                        ui.text(&message.time)
                            .text_size(12)
                            .tabular_nums(true)
                            .muted();
                        if !mine {
                            reply |= more(ui, message, selection);
                        }
                    });
                    reply |= bubble(ui, message, cap, photo, selection);
                });
            if mine {
                avatar(ui, &message.avatar, message.color, size);
            }
        });
    reply
}

fn bubble(
    ui: &mut Ui<'_>,
    message: &Message,
    cap: f32,
    photo: Photo<'_>,
    selection: &mut Selection,
) -> bool {
    let theme = ui.theme();
    let mine = message.mine;
    let color = match (mine, theme.is_dark()) {
        (false, _) => theme.surface,
        (true, false) => Color::hex(0xE1E8FF),
        (true, true) => Color::hex(0x303E69),
    };
    let mut reply = false;
    let (_, card) = ui
        .column()
        .max_w(cap)
        .px(13)
        .py(10)
        .gap(8)
        .bg(color)
        .rounded(14)
        .when(mine, |c| c.rounded_tr(4))
        .when(!mine, |c| c.rounded_tl(4))
        .shadow(3, 1, theme.shadow)
        .children_with_response(|ui| {
            if let Some(quote) = &message.quote {
                ui.row()
                    .gap(8)
                    .py(6)
                    .px(8)
                    .rounded(6)
                    .bg(theme.accent.alpha(0.08))
                    .children(|ui| {
                        ui.icon(IconName::Quote).size(15).text_color(theme.accent);
                        ui.text(quote).text_sm().muted().line_clamp(2);
                    });
            }
            photo.show(ui, message, cap - 26.0, |ui, target, slot| {
                ui.context_menu(target)
                    .children(|ui| reply |= actions(ui, message, selection, Some(slot)));
            });
            if let Some(file) = &message.file {
                ui.row().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::File).size(22).text_color(theme.accent);
                    ui.text(file).font_medium().line_clamp(2);
                });
            }
            if !message.text.is_empty() {
                let body = ui
                    .text(&message.text)
                    .text_size(15)
                    .line_height(23)
                    .selectable()
                    .response();
                ui.context_menu(&body)
                    .children(|ui| reply |= actions(ui, message, selection, None));
            }
        });
    ui.context_menu(&card)
        .children(|ui| reply |= actions(ui, message, selection, None));
    reply
}

fn more(ui: &mut Ui<'_>, message: &Message, selection: &mut Selection) -> bool {
    let mut reply = false;
    let more = ui
        .button("消息操作")
        .small()
        .ghost()
        .icon(IconName::More)
        .icon_only()
        .tooltip("复制或回复")
        .response();
    ui.dropdown_menu(&more)
        .children(|ui| reply = actions(ui, message, selection, None));
    reply
}

fn actions(
    ui: &mut Ui<'_>,
    message: &Message,
    selection: &mut Selection,
    slot: Option<usize>,
) -> bool {
    let reply = ui.menu_item("回复").icon(IconName::Undo).clicked();
    if !message.text.is_empty() && ui.menu_item("复制文本").icon(IconName::Copy).clicked() {
        ui.copy_text(&message.text);
        ui.toast("已复制文本");
    }
    if let Some(slot) = slot.or_else(|| (message.images.len() == 1).then_some(0))
        && let Some(bytes) = message.images[slot].bytes.as_deref()
        && ui.menu_item("复制图片").icon(IconName::Image).clicked()
    {
        media::copy(ui, bytes);
    }
    if let Some(file) = &message.file
        && ui.menu_item("复制文件名").icon(IconName::File).clicked()
    {
        ui.copy_text(file);
        ui.toast("已复制文件名");
    }
    selection.menu(ui, message);
    reply
}
