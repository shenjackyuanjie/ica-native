use chrono::{Datelike, Local};
use cpui::{Bitmap, Color, CursorIcon, IconName, Ui};

use super::{
    actions::{Action, Actions},
    body, content,
    media::Photo,
};
use crate::{model::Message, shell::avatar_image};

pub fn show(
    ui: &mut Ui<'_>,
    width: f32,
    compact: bool,
    avatar: Option<Bitmap>,
    photo: Photo<'_>,
    mut actions: Actions<'_>,
) -> Option<Action> {
    let msg = actions.message;
    if msg.system || msg.hidden {
        ui.row()
            .w_fill()
            .px(20)
            .py(8)
            .gap(8)
            .items_center()
            .justify_center()
            .children(|ui| {
                ui.text(if msg.hidden {
                    "消息已隐藏"
                } else {
                    &msg.text
                })
                .muted()
                .text_sm()
                .selectable();
                if !msg.time.is_empty() {
                    ui.text(timestamp(msg)).muted().text_size(11);
                }
            });
        return None;
    }
    let width = width
        - if actions.selection.active() {
            44.0
        } else {
            0.0
        };
    let narrow = width < 480.0 || compact;
    let inset = if narrow { 10.0 } else { 22.0 };
    let size = if narrow { 30.0 } else { 36.0 };
    let cap = (width - 2.0 * inset - size - 12.0)
        .min(width * 0.78)
        .clamp(80.0, 640.0);
    ui.row()
        .w_fill()
        .px(inset)
        .py(if compact { 3 } else { 8 })
        .gap(10)
        .items_start()
        .when(msg.mine, |row| row.justify_end())
        .children(|ui| {
            actions.selection.checkbox(ui, msg);
            if !msg.mine {
                sender(ui, &mut actions, avatar.clone(), size);
            }
            ui.column()
                .max_w(cap)
                .gap(if compact { 0 } else { 3 })
                .when(msg.mine, |c| c.items_end())
                .children(|ui| {
                    header(ui, &mut actions, cap);
                    bubble(ui, &mut actions, cap, compact, photo);
                });
            if msg.mine {
                sender(ui, &mut actions, avatar, size);
            }
        });
    actions.pending
}

fn sender(ui: &mut Ui<'_>, actions: &mut Actions<'_>, image: Option<Bitmap>, size: f32) {
    let msg = actions.message;
    let (_, avatar) = ui.row().size(size, size).children_with_response(|ui| {
        avatar_image(ui, &msg.avatar, msg.color, size, image);
    });
    if actions.member() {
        ui.tooltip(&avatar, "查看成员资料");
        if avatar.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if avatar.clicked() {
            actions.pending = Some(Action::Profile(msg.sender_id));
        }
        actions.context(ui, &avatar, None);
    }
}

fn timestamp(msg: &Message) -> String {
    let Some(time) =
        chrono::DateTime::from_timestamp_millis(msg.timestamp_ms).filter(|_| msg.timestamp_ms > 0)
    else {
        return msg.time.clone();
    };
    let local = time.with_timezone(&Local);
    let now = Local::now();
    if now.date_naive() == local.date_naive() && !msg.time.is_empty() {
        return msg.time.clone();
    }
    let format = if now.year() == local.year() {
        "%m/%d %H:%M"
    } else {
        "%Y/%m/%d %H:%M"
    };
    local.format(format).to_string()
}

fn header(ui: &mut Ui<'_>, actions: &mut Actions<'_>, cap: f32) {
    let msg = actions.message;
    let stamp = timestamp(msg);
    let reserved = if stamp.len() > 11 {
        172.0
    } else if stamp.len() > 8 {
        130.0
    } else {
        94.0
    };
    ui.row().max_w(cap).items_center().gap(7).children(|ui| {
        if msg.mine {
            actions.more(ui);
        }
        if !msg.mine {
            let role = match msg.role.trim().to_ascii_lowercase().as_str() {
                "owner" => "群主",
                "admin" | "administrator" => "管理员",
                _ => "",
            };
            let title = if msg.title.trim().is_empty() {
                role
            } else {
                msg.title.trim()
            };
            let badge = actions.group && !title.is_empty() && cap > reserved + 140.0;
            let available = (cap - reserved - if badge { 90.0 } else { 0.0 }).max(34.0);
            ui.column().max_w(available).children(|ui| {
                ui.text(&msg.author)
                    .text_size(13)
                    .font_semibold()
                    .truncate()
                    .tooltip(&msg.author);
            });
            if badge {
                let ink = ui.theme().accent;
                ui.row()
                    .max_w(82)
                    .bg(ink.alpha(0.1))
                    .px(5)
                    .py(1)
                    .rounded(4)
                    .children(|ui| {
                        ui.text(title)
                            .text_size(11)
                            .text_color(ink)
                            .truncate()
                            .tooltip(format_args!("{role} {title}"));
                    });
            }
        }
        ui.text(stamp).text_size(12).tabular_nums(true).muted();
        if !msg.mine {
            actions.more(ui);
        }
    });
}

fn bubble(ui: &mut Ui<'_>, actions: &mut Actions<'_>, cap: f32, compact: bool, photo: Photo<'_>) {
    let msg = actions.message;
    let theme = ui.theme();
    let color = match (msg.mine, theme.is_dark()) {
        (false, _) => theme.surface,
        (true, false) => Color::hex(0xE1E8FF),
        (true, true) => Color::hex(0x303E69),
    };
    let padding = if compact { 10.0 } else { 13.0 };
    let (_, card) = ui
        .column()
        .max_w(cap)
        .px(padding)
        .py(if compact { 6 } else { 10 })
        .gap(7)
        .bg(color)
        .rounded(14)
        .when(msg.mine, |c| c.rounded_tr(4))
        .when(!msg.mine, |c| c.rounded_tl(4))
        .shadow(3, 1, theme.shadow)
        .children_with_response(|ui| {
            if let Some(quote) = &msg.quote {
                let (_, target) = ui
                    .row()
                    .gap(8)
                    .py(6)
                    .px(8)
                    .rounded(6)
                    .bg(theme.accent.alpha(0.08))
                    .children_with_response(|ui| {
                        ui.icon(IconName::Quote).size(15).text_color(theme.accent);
                        ui.text(content::readable(quote))
                            .text_sm()
                            .muted()
                            .line_clamp(2);
                    });
                if msg.quote_id.as_deref().is_some_and(|id| !id.is_empty()) {
                    ui.tooltip(&target, "定位原消息");
                    if target.hovered() {
                        ui.set_cursor(CursorIcon::Pointer);
                    }
                    if target.clicked() {
                        actions.pending = Some(Action::LocateQuote);
                    }
                }
            }
            if actions.hide_images && !msg.images.is_empty() {
                ui.text(format_args!(
                    "已隐藏 {} 张图片 · 可在偏好设置中开启",
                    msg.images.len()
                ))
                .muted()
                .text_sm();
            } else {
                photo.show(ui, msg, cap - 2.0 * padding, |ui, target, slot| {
                    actions.context(ui, target, Some(slot))
                });
            }
            if let Some(file) = &msg.file {
                ui.row().items_center().gap(8).children(|ui| {
                    ui.icon(IconName::File).size(22).text_color(theme.accent);
                    ui.text(file).font_medium().line_clamp(2);
                });
            }
            if let Some(forward) = &msg.forward
                && forward.show(ui)
            {
                actions.pending = Some(Action::OpenForward);
            }
            if !msg.text.is_empty()
                && (msg.forward.is_none() || msg.text.trim() != "[合并转发]")
                && let Some(id) = body::show(ui, msg, actions.group, compact, |ui, target| {
                    actions.context(ui, target, None)
                })
            {
                actions.pending = Some(Action::Profile(id));
            }
        });
    actions.context(ui, &card, None);
}
