//! 聊天记录条目：作者、时间、气泡、附件与转发卡片的排布。

mod quote;
mod transcript;

use chrono::{Datelike, Local};
use cpui::{Bitmap, Color, CursorIcon, IconName, Response, Ui};

use crate::chat::history::{
    actions::{Action, Actions},
    body, content,
    media::Photo,
};
use crate::{
    chat::shell::{AvatarShape, AvatarShapeUi as _},
    media::voice::{self, PlayStage, Tile},
    model::{Message, QUOTE_ATTACHMENT_PLACEHOLDER},
    preferences::{Density, Reading},
};

pub struct Options<'a> {
    pub width: f32,
    pub reading: Reading,
    pub bubble_color: Color,
    pub joined: bool,
    pub voices: &'a [(usize, Tile)],
}

pub fn show(
    ui: &mut Ui<'_>,
    opts: Options<'_>,
    avatar: Option<Bitmap>,
    photo: Option<Photo<'_>>,
    mut actions: Actions<'_>,
) -> (Option<Action>, Response) {
    let Options {
        width,
        reading,
        bubble_color,
        joined,
        voices,
    } = opts;
    let msg = actions.message;
    let interactive = actions.body_interactive();
    if msg.hidden || (msg.system && !msg.recalled()) {
        let ((), row) = ui
            .row()
            .w_fill()
            .px(20)
            .py(8)
            .gap(8)
            .items_center()
            .justify_center()
            .children_with_response(|ui| {
                ui.text(if msg.hidden {
                    "消息已隐藏"
                } else {
                    &msg.text
                })
                .muted()
                .text_sm()
                .when(interactive, |text| text.selectable());
                if msg.hidden {
                    let revealing = actions.selection.revealing(&msg.remote_id);
                    if ui
                        .button(if revealing {
                            "恢复中…"
                        } else {
                            "恢复显示"
                        })
                        .ghost()
                        .small()
                        .disabled(revealing || !interactive)
                        .clicked()
                    {
                        actions.pending = Some(Action::Reveal);
                    }
                }
                if !msg.time.is_empty() {
                    ui.text(timestamp(msg)).muted().text_size(11);
                }
            });
        return (actions.pending, row);
    }
    let width = width - if interactive { 0.0 } else { 44.0 };
    let compact = reading.density.compact();
    let plain = reading.density.text_only();
    // 气泡布局本来就把自己的消息放右边；纯文本布局由偏好决定，默认也靠右。
    let right = msg.mine && (!plain || !reading.left_align_self);
    let narrow = width < 480.0 || compact;
    let inset = if narrow { 10.0 } else { 22.0 };
    let size = if plain {
        20.0
    } else if compact {
        24.0
    } else if narrow {
        30.0
    } else {
        36.0
    };
    let gap = if plain { 7.0 } else { 10.0 };
    let avatar_space = if reading.show_avatar() {
        size + gap
    } else {
        0.0
    };
    // 连发气泡的操作按钮与正文并排，首条消息的按钮则在作者行内。
    let more_space = if joined && !plain && !actions.preview {
        Actions::MORE_WIDTH + gap
    } else {
        0.0
    };
    let available_cap = (width - 2.0 * inset - avatar_space - more_space).max(80.0);
    // 宽窗按聊天区而非整窗限宽；短消息仍按内容收缩。
    let cap = if narrow {
        available_cap.min(width * 0.78).clamp(80.0, 640.0)
    } else {
        available_cap.min(width * 0.8)
    };
    let padding = match reading.density {
        Density::Comfortable => 8,
        Density::Compact | Density::Qq2008 => 3,
        Density::Plain => 1,
    };
    let extra = if joined {
        0
    } else {
        u32::from(reading.extra_gap.min(24))
    };
    let ((), row) = ui
        .row()
        .w_fill()
        .px(inset)
        // 留白主要放在新发言组之前，连发气泡间只留一条窄缝。
        .pt(if joined {
            1
        } else {
            padding * 2 - padding.min(3) + extra
        })
        .pb(padding.min(3))
        .gap(gap)
        .items_start()
        .when(right, |row| row.justify_end())
        .children_with_response(|ui| {
            actions.selection.checkbox(ui, msg);
            if reading.show_avatar() && !right {
                sender(
                    ui,
                    &mut actions,
                    avatar.clone(),
                    size,
                    joined,
                    reading.avatar_shape,
                );
            }
            if plain {
                transcript::show(
                    ui,
                    &mut actions,
                    reading,
                    joined,
                    (width - avatar_space, inset),
                    photo,
                );
            } else {
                if joined && msg.mine {
                    actions.more(ui);
                }
                ui.column()
                    .max_w(cap)
                    .gap(if compact { 0 } else { 3 })
                    .when(msg.mine, |c| c.items_end())
                    .children(|ui| {
                        if !joined {
                            header(ui, &mut actions, cap);
                        }
                        bubble(ui, &mut actions, cap, reading, bubble_color, voices, photo);
                        if !msg.system {
                            reactions_bar(ui, &mut actions, cap);
                        }
                    });
                if joined && !msg.mine {
                    actions.more(ui);
                }
            }
            if reading.show_avatar() && right {
                sender(ui, &mut actions, avatar, size, joined, reading.avatar_shape);
            }
        });
    (actions.pending, row)
}

/// 按 UTF-16 偏移稳定排序，返回 UTF-8 字节边界和原图槽位。缺字段、越界、
/// 拆开代理对或混有普通文件时整条回退到旧布局，不显示半条消息。
pub fn image_positions(msg: &Message) -> Option<Vec<(usize, usize)>> {
    if msg.text.is_empty()
        || msg.images.is_empty()
        || msg.file.is_some()
        || msg.forward.is_some()
        || msg.images.len() != msg.reply_files.len()
    {
        return None;
    }
    let mut slots = Vec::with_capacity(msg.images.len());
    for (slot, file) in msg.reply_files.iter().enumerate() {
        slots.push((file.order? as usize, slot));
    }
    slots.sort_by_key(|&(order, _)| order);
    let mut chars = msg.text.chars();
    let (mut units, mut bytes) = (0, 0);
    for (order, _) in &mut slots {
        while units < *order {
            let c = chars.next()?;
            units += c.len_utf16();
            bytes += c.len_utf8();
        }
        if units != *order {
            return None;
        }
        *order = bytes;
    }
    Some(slots)
}

pub enum MixedPart {
    Text(std::ops::Range<usize>),
    Image(usize),
}

/// 把已校验的图片位置展开成非空正文与原图槽位，保留同位置图片的顺序。
pub fn mixed_parts(
    text_len: usize,
    positions: Vec<(usize, usize)>,
) -> impl Iterator<Item = MixedPart> {
    positions
        .into_iter()
        .map(|(offset, slot)| (offset, Some(slot)))
        .chain(std::iter::once((text_len, None)))
        .scan(0, |start, (end, slot)| {
            let text = (*start < end).then_some(MixedPart::Text(*start..end));
            *start = end;
            Some(text.into_iter().chain(slot.map(MixedPart::Image)))
        })
        .flatten()
}

fn message_text(ui: &mut Ui<'_>, actions: &mut Actions<'_>, reading: Reading, max_width: f32) {
    let msg = actions.message;
    if msg.markdown && actions.original_markdown.contains(&msg.id) {
        if body::show_original(
            ui,
            &msg.text,
            max_width,
            actions.body_interactive(),
            |ui, target| {
                actions.context(ui, target, None);
            },
        ) {
            actions.original_markdown.remove(&msg.id);
            ui.request_repaint();
        }
        return;
    }
    for range in crate::chat::forward::body_ranges(&msg.text, msg.forward.as_ref()) {
        if !range.is_empty() {
            text_part(ui, actions, reading, range, max_width);
        }
    }
}

fn text_part(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    reading: Reading,
    range: std::ops::Range<usize>,
    max_width: f32,
) {
    if let Some(action) = body::show(
        ui,
        actions.message,
        range,
        body::BodyInteraction {
            group: actions.group,
            enabled: actions.body_interactive(),
        },
        reading,
        max_width,
        |ui, target| {
            actions.context(ui, target, None);
        },
    ) {
        actions.pending = Some(match action {
            body::BodyAction::Command(command, reply) => Action::BotCommand(command, reply),
            body::BodyAction::Mention(id, name) => Action::MentionUser(id, name),
            body::BodyAction::OpenFlash(share) => Action::OpenFlash(share),
        });
    }
}

fn sender(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    image: Option<Bitmap>,
    size: f32,
    joined: bool,
    shape: AvatarShape,
) {
    if joined {
        ui.row().w(size).h(1).children(|_| ());
        return;
    }
    let msg = actions.message;
    let ((), avatar) = ui.row().size(size, size).children_with_response(|ui| {
        shape.show(ui, &msg.avatar, msg.color, size, image.as_ref());
    });
    if actions.member() {
        if actions.body_interactive() && avatar.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if actions.body_interactive() && avatar.double_clicked() {
            actions.pending = Some(Action::Poke(msg.sender_id));
        } else if actions.body_interactive() && avatar.clicked() {
            actions.pending = Some(Action::Profile(msg.sender_id));
        }
        // 头像右键只给成员操作，正文和气泡仍用消息菜单。
        actions.member_menu(ui, &avatar);
    }
}

fn revealed_recall(msg: &Message) -> bool {
    msg.visibility.deleted && msg.visibility.reveal && !msg.hidden
}

fn recall_marker(ui: &mut Ui<'_>, msg: &Message) {
    let ink = ui.theme().muted_foreground;
    ui.row().items_center().gap(5).children(|ui| {
        ui.icon(IconName::Ban).size(13).text_color(ink);
        ui.text("已撤回 · 已手动显示")
            .text_sm()
            .text_color(ink)
            .tooltip(recall_label(msg));
    });
}

pub fn recall_label(msg: &Message) -> String {
    let Some(info) = &msg.recall_info else {
        return "消息已撤回".into();
    };
    let Some(time) = info
        .time
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|time| time.with_timezone(&Local).format("%Y/%m/%d %H:%M:%S"))
    else {
        return "消息已撤回".into();
    };
    if info.operator.is_empty() {
        "消息已撤回".into()
    } else {
        format!("消息于 {time} 被 {} 撤回", info.operator)
    }
}

pub fn timestamp(msg: &Message) -> String {
    let Some(time) =
        chrono::DateTime::from_timestamp_millis(msg.timestamp_ms).filter(|_| msg.timestamp_ms > 0)
    else {
        return msg.time.clone();
    };
    let local = time.with_timezone(&Local);
    let now = Local::now();
    let format = if now.year() != local.year() {
        "%Y/%m/%d %H:%M:%S"
    } else if now.date_naive() == local.date_naive() {
        "%H:%M:%S"
    } else {
        "%m/%d %H:%M:%S"
    };
    local.format(format).to_string()
}

fn header(ui: &mut Ui<'_>, actions: &mut Actions<'_>, cap: f32) {
    let msg = actions.message;
    let stamp = timestamp(msg);
    let reserved = if stamp.len() > 14 {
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
            let author_color = ui.theme().muted_foreground;
            ui.column().max_w(available).children(|ui| {
                ui.text(&msg.author)
                    .text_size(13)
                    .text_color(author_color)
                    .truncate();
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
                        ui.text(title).text_size(11).text_color(ink).truncate();
                    });
            }
        }
        // 原版消息时间戳 10px；深色下比普通次要文字更亮。
        let stamp_color = if ui.theme().is_dark() {
            ui.theme().foreground.alpha(0.88)
        } else {
            ui.theme().muted_foreground
        };
        ui.text(stamp)
            .text_size(10)
            .tabular_nums(true)
            .text_color(stamp_color);
        if !msg.mine {
            actions.more(ui);
        }
    });
}

fn bubble(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    cap: f32,
    reading: Reading,
    color: Color,
    voices: &[(usize, Tile)],
    mut photo: Option<Photo<'_>>,
) {
    let msg = actions.message;
    let theme = ui.theme();
    let compact = reading.density.compact();
    let padding = if compact { 10.0 } else { 13.0 };
    // CPUI 的文本最小宽度取最宽单词；直接限制正文叶节点，不让无断点长串越过气泡内边距。
    let content_width = (cap - 2.0 * padding).max(1.0);
    let revealed_recall = revealed_recall(msg);
    let ((), card) = ui
        .column()
        .max_w(cap)
        .px(padding)
        .py(if compact { 6 } else { 10 })
        .gap(7)
        .bg(if msg.recalled() || revealed_recall {
            theme.muted
        } else {
            color
        })
        .when(revealed_recall, |bubble| bubble.muted())
        .rounded(14)
        .when(msg.mine, |c| c.rounded_tr(4))
        .when(!msg.mine, |c| c.rounded_tl(4))
        .shadow(3, 1, theme.shadow)
        .children_with_response(|ui| {
            let mut mixed = false;
            if revealed_recall {
                recall_marker(ui, msg);
            }
            if !msg.recalled() {
                if let Some(quote) = &msg.quote {
                    // 气泡与引用卡片的左右内边距都算在气泡宽度上限内。
                    let available = (cap - 2.0 * (padding + 10.0)).max(0.0);
                    let lines = (3 * body::line_height(compact)) as f32 * theme.text_scale;
                    reply(
                        ui,
                        actions,
                        quote,
                        available,
                        (padding, lines),
                        photo.as_mut(),
                    );
                }
                if actions.hide_images && !msg.images.is_empty() {
                    ui.text(format_args!(
                        "已隐藏 {} 张图片 · 可在偏好设置中开启",
                        msg.images.len()
                    ))
                    .muted()
                    .text_sm();
                } else if let Some(photo) = photo {
                    mixed = show_images(ui, actions, reading, content_width, photo);
                }
                if !msg.downloads.is_empty() {
                    attachments_card(ui, actions, voices, reading);
                } else if let Some(file) = &msg.file {
                    ui.row().items_center().gap(8).children(|ui| {
                        ui.icon(IconName::File).size(22).text_color(theme.accent);
                        ui.text(file).font_medium().line_clamp(2);
                    });
                }
                if let Some(forward) = &msg.forward
                    && forward.show(ui, actions.body_interactive(), |ui, target| {
                        actions.context(ui, target, None);
                    })
                {
                    actions.pending = Some(Action::OpenForward);
                }
                if msg.forward.is_none()
                    && let Some(code) = &msg.code
                    && let Some((title, desc, source)) = struct_card_preview(code)
                {
                    ui.column()
                        .w_fill()
                        .p(8)
                        .gap(4)
                        .rounded(8)
                        .bg(theme.muted)
                        .children(|ui| {
                            ui.row().items_center().gap(6).children(|ui| {
                                ui.icon(IconName::Code).size(14).text_color(theme.accent);
                                ui.text(title).font_semibold().line_clamp(2);
                            });
                            if let Some(desc) = desc {
                                ui.text(desc).text_sm().muted().line_clamp(3);
                            }
                            if let Some(src) = source {
                                ui.text(src).text_size(11).muted();
                            }
                        });
                }
                show_feed_cover(ui, actions, reading.disable_links);
            }
            if mixed {
                return;
            }
            if msg.recalled() {
                let (label, _) = ui.row().items_center().gap(6).children_with_response(|ui| {
                    let ink = theme.muted_foreground;
                    ui.icon(IconName::Ban).size(15).text_color(ink);
                    ui.text(recall_label(msg))
                        .text_size(if compact { 13 } else { 14 })
                        .text_color(ink)
                        .when(actions.body_interactive(), |text| text.selectable())
                        .response()
                });
                actions.context(ui, &label, None);
            } else if let Some(game) = game_badge(msg) {
                ui.row()
                    .px(10)
                    .py(4)
                    .gap(6)
                    .rounded_full()
                    .bg(theme.accent.alpha(0.12))
                    .items_center()
                    .children(|ui| {
                        ui.text(game).font_semibold().text_color(theme.accent);
                    });
            } else if !msg.text.is_empty() {
                message_text(ui, actions, reading, content_width);
            }
        });
    actions.context(ui, &card, None);
}

fn reply(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    quote: &str,
    available: f32,
    (bubble_padding, height): (f32, f32),
    mut photo: Option<&mut Photo<'_>>,
) {
    let msg = actions.message;
    let (author, body) = quote_parts(msg.quote_author.as_deref(), quote);
    let locatable = msg.quote_id.as_deref().is_some_and(|id| !id.is_empty());
    let source = photo.as_ref().and_then(|p| p.quote_source);
    let thumbnail = if !actions.hide_images && available >= 1.0 {
        photo.as_deref_mut().and_then(quote_image)
    } else {
        None
    };
    // 只有真实有预览图才要求 CPUI 用本次排版测得的气泡宽度重新收口。
    let width = if thumbnail.is_some() {
        let content_width = ui.available_width().min(available + 20.0);
        available.min(content_width * 0.5 + bubble_padding)
    } else {
        0.0
    };
    let body = if body.trim().is_empty() && source.is_some() {
        QUOTE_ATTACHMENT_PLACEHOLDER
    } else {
        body
    };
    let replaces_placeholder = thumbnail.is_some()
        && body == QUOTE_ATTACHMENT_PLACEHOLDER
        && source.is_some_and(|m| m.text.trim().is_empty() && m.file.is_none());
    let reply_bg = Color::hex(0x000000).alpha(if ui.theme().is_dark() { 0.18 } else { 0.08 });
    let reply_author = actions.reply_author;
    let (photo_target, target) = ui
        .column()
        .gap(2)
        .py(8)
        .px(10)
        .rounded(4)
        .bg(reply_bg)
        .children_with_response(|ui| {
            if author.is_some() || locatable {
                ui.row().w_fill().items_center().gap(4).children(|ui| {
                    if let Some(author) = author {
                        ui.text(author)
                            .text_size(12)
                            .line_height(15)
                            .text_color(reply_author)
                            .truncate()
                            .w_fill();
                    } else {
                        ui.spacer();
                    }
                    if locatable {
                        ui.icon(IconName::ArrowUp).size(15).text_color(reply_author);
                    }
                });
            }
            let photo_target = match (photo, source, thumbnail) {
                (Some(photo), Some(source), Some((slot, image))) => {
                    Some(photo.show_quote(ui, source, slot, &image, (width, height)))
                }
                _ => None,
            };
            if !replaces_placeholder {
                quote::show(ui, body, available, actions.reply_text);
            }
            photo_target
        });
    if locatable && actions.body_interactive() {
        if target.hovered() && !photo_target.as_ref().is_some_and(|p| p.hovered()) {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if target.clicked() && !photo_target.as_ref().is_some_and(|p| p.clicked()) {
            actions.pending = Some(Action::LocateQuote);
        }
    }
}

pub fn show_images(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    reading: Reading,
    width: f32,
    mut photo: Photo<'_>,
) -> bool {
    let msg = actions.message;
    // 与转发详情一致：Markdown 整段解析，不能在链接中间按附件偏移切开。
    let Some(slots) = (!msg.markdown).then(|| image_positions(msg)).flatten() else {
        photo.show(ui, msg, width, None, |ui, target, slot| {
            actions.context(ui, target, Some(slot));
        });
        return false;
    };
    for part in mixed_parts(msg.text.len(), slots) {
        match part {
            MixedPart::Text(range) => text_part(ui, actions, reading, range, width),
            MixedPart::Image(slot) => {
                photo.show(ui, msg, width, Some(slot), |ui, target, slot| {
                    actions.context(ui, target, Some(slot));
                });
            }
        }
    }
    true
}

pub fn quote_image(photo: &mut Photo<'_>) -> Option<(usize, Bitmap)> {
    let source = photo.quote_source?;
    let ordered = image_positions(source);
    let slots = (0..source.images.len()).map(|i| ordered.as_ref().map_or(i, |s| s[i].1));
    photo.quote_image(source, slots)
}

/// Electron 的回复卡片把被引用发言人单独放在第一行；`quote` 仍保留 `作者：正文` 供草稿与协议复用。
fn quote_parts<'a>(author: Option<&'a str>, quote: &'a str) -> (Option<&'a str>, &'a str) {
    if let Some(author) = author {
        let prefix = format!("{author}：");
        return (Some(author), quote.strip_prefix(&prefix).unwrap_or(quote));
    }
    (None, quote)
}

fn attachments_card(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    voices: &[(usize, Tile)],
    reading: Reading,
) {
    let msg = actions.message;
    let theme = ui.theme();
    let interactive = actions.body_interactive();
    for (slot, dl) in msg.downloads.iter().enumerate() {
        let kind = dl.file_type.to_ascii_lowercase();
        let name = dl.name.as_deref().unwrap_or("附件");
        let lower_name = name.to_ascii_lowercase();
        let is_video = kind.starts_with("video/")
            || kind == "video"
            || [".mp4", ".mov", ".mkv", ".webm", ".avi", ".flv"]
                .iter()
                .any(|ext| lower_name.ends_with(ext));

        if voice::is_audio(dl) {
            let tile = voices
                .iter()
                .find(|(index, _)| *index == slot)
                .map(|(_, tile)| tile);
            if voice_card(ui, tile, interactive) {
                actions.pending = Some(Action::PlayVoice(slot));
            }
            continue;
        }

        // 隐藏视频：只留占位与文件名，不提供播放与缩略渲染入口。
        if is_video && reading.hide_videos {
            ui.row()
                .w_fill()
                .p(6)
                .gap(8)
                .rounded(8)
                .bg(theme.muted)
                .items_center()
                .children(|ui| {
                    ui.icon(IconName::Video).size(20).text_color(theme.accent);
                    ui.text(name).text_sm().muted().truncate();
                });
            continue;
        }

        let size_hint = dl.size.filter(|&s| s > 0).map_or_default(|s| {
            if s >= 1024 * 1024 {
                format!("{:.1} MiB", s as f64 / (1024.0 * 1024.0))
            } else {
                format!("{} KiB", (s as u64).div_ceil(1024))
            }
        });
        let video_waker = actions.video_waker.clone();
        let video_thumbnail = if is_video {
            actions.video_thumbnails.as_deref_mut().and_then(|cache| {
                video_waker.as_ref().and_then(|waker| {
                    dl.thumbnail
                        .as_deref()
                        .and_then(|url| cache.get(url, waker))
                })
            })
        } else {
            None
        };

        ui.column()
            .w_fill()
            .p(6)
            .gap(4)
            .rounded(8)
            .bg(theme.muted)
            .children(|ui| {
                if let Some(bitmap) = &video_thumbnail {
                    let (image_width, image_height) = bitmap.size();
                    let width = ui.available_width().clamp(1.0, 360.0);
                    let scale = (width / image_width as f32)
                        .min(180.0 / image_height as f32)
                        .min(1.0);
                    let (width, height) = (image_width as f32 * scale, image_height as f32 * scale);
                    ui.row()
                        .w_fill()
                        .h(height)
                        .center()
                        .rounded(6)
                        .overflow_hidden()
                        .children(|ui| {
                            ui.image(bitmap).size(width, height).alt("视频缩略图");
                        });
                }
                ui.row().items_center().gap(8).children(|ui| {
                    ui.icon(if is_video {
                        IconName::Video
                    } else {
                        IconName::File
                    })
                    .size(20)
                    .text_color(theme.accent);
                    ui.text(name).font_medium().line_clamp(2).w_fill();
                    if !size_hint.is_empty() {
                        ui.text(&size_hint).text_size(11).muted();
                    }
                });
                ui.flow().gap(4).children(|ui| {
                    if is_video
                        && let Some(url) = crate::media::transfers::video_link(&dl.url)
                        && ui
                            .button("浏览器播放")
                            .disabled(!interactive)
                            .icon(IconName::Play)
                            .primary()
                            .small()
                            .clicked()
                    {
                        actions.pending = Some(Action::PlayVideoLink(url));
                    }
                    if is_video
                        && ui
                            .button("详情/播放")
                            .disabled(!interactive)
                            .outline()
                            .small()
                            .clicked()
                    {
                        actions.pending = Some(Action::OpenVideo(slot));
                    }
                    if ui
                        .button("下载")
                        .disabled(!interactive)
                        .outline()
                        .small()
                        .clicked()
                    {
                        actions.pending = Some(Action::DownloadFile(slot));
                    }
                    if ui
                        .button("另存为")
                        .disabled(!interactive)
                        .ghost()
                        .small()
                        .clicked()
                    {
                        actions.pending = Some(Action::SaveFileAs(slot));
                    }
                    if !dl.url.is_empty()
                        && ui
                            .button("复制链接")
                            .disabled(!interactive)
                            .ghost()
                            .small()
                            .clicked()
                    {
                        ui.copy_text(&dl.url);
                        ui.toast("已复制文件地址");
                    }
                });
            });
    }
}

fn reactions_bar(ui: &mut Ui<'_>, actions: &mut Actions<'_>, cap: f32) {
    let msg = actions.message;
    if msg.reactions.is_empty() {
        return;
    }
    ui.flow().max_w(cap).gap(4).children(|ui| {
        for (i, r) in msg.reactions.iter().enumerate() {
            let emoji = crate::chat::message_ops::dialogs::reaction_label(&r.id, r.kind);
            let label = format!("{emoji} {}", r.count);
            ui.key(("react", msg.id, i), |ui| {
                let btn = ui
                    .button(label)
                    .small()
                    .disabled(!actions.body_interactive());
                let btn = if r.clicked {
                    btn.primary()
                } else {
                    btn.outline()
                };
                if btn.clicked() {
                    actions.pending = Some(Action::ToggleReaction(r.id.clone(), r.kind));
                }
            });
        }
    });
}

fn voice_card(ui: &mut Ui<'_>, tile: Option<&Tile>, interactive: bool) -> bool {
    let theme = ui.theme();
    let stage = tile.and_then(|tile| tile.stage);
    let duration = tile.and_then(|tile| tile.duration);
    let position = tile.map_or_default(|tile| tile.position);
    let (label, icon) = match stage {
        Some(PlayStage::Loading) => ("取消加载", IconName::Loader),
        Some(PlayStage::Playing) => ("暂停语音", IconName::Pause),
        Some(PlayStage::Paused) => ("继续播放", IconName::Play),
        Some(PlayStage::Failed) => ("重试语音", IconName::Play),
        _ => ("播放语音", IconName::Play),
    };
    if matches!(stage, Some(PlayStage::Loading | PlayStage::Playing)) {
        ui.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let mut clicked = false;
    ui.column()
        .w_fill()
        .p(6)
        .gap(4)
        .rounded(8)
        .bg(theme.muted)
        .children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                clicked = ui
                    .button(label)
                    .icon(icon)
                    .outline()
                    .small()
                    .disabled(!interactive)
                    .clicked();
                let time = match duration {
                    Some(total) if stage.is_some() => format!(
                        "{} / {}",
                        voice::clock(position, stage == Some(PlayStage::Finished)),
                        voice::clock(total, true)
                    ),
                    Some(total) => voice::clock(total, true),
                    None if stage == Some(PlayStage::Loading) => "正在加载语音…".into(),
                    None => "时长待读取".into(),
                };
                ui.text(time).text_sm().muted();
            });
            if let Some(total) = duration.filter(|total| !total.is_zero()) {
                let width = ui.available_width().clamp(1.0, 220.0);
                let fraction = (position.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0);
                ui.row()
                    .w(width)
                    .h(3)
                    .rounded(2)
                    .bg(theme.border)
                    .children(|ui| {
                        if fraction > 0.0 {
                            ui.row()
                                .w(width * fraction)
                                .h(3)
                                .rounded(2)
                                .bg(theme.accent);
                        }
                    });
            }
            if let Some(error) = tile.and_then(|tile| tile.error.as_deref()) {
                ui.text(error).text_sm().text_color(theme.danger);
            }
        });
    clicked
}

fn game_badge(msg: &Message) -> Option<String> {
    if let Some(raw) = &msg.raw_msg {
        let list = match raw {
            serde_json::Value::Array(arr) => arr.as_slice(),
            serde_json::Value::Object(_) => std::slice::from_ref(raw),
            _ => &[],
        };
        for item in list {
            match item.get("type").and_then(serde_json::Value::as_str) {
                Some("rps") => {
                    let id = item
                        .pointer("/data/id")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(1);
                    let name = match id {
                        1 => "布 🖐️",
                        2 => "剪刀 ✌️",
                        _ => "石头 ✊",
                    };
                    return Some(format!("猜拳：{name}"));
                }
                Some("dice") => {
                    let id = item
                        .pointer("/data/id")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(1);
                    return Some(format!("骰子：🎲 {id} 点"));
                }
                Some("shake") => return Some("⚡ 窗口抖动".into()),
                _ => {}
            }
        }
    }
    let t = msg.text.trim();
    if t.starts_with("[猜拳") || t.starts_with("[骰子") || t == "[窗口抖动]" {
        return Some(t.trim_matches(['[', ']']).to_owned());
    }
    None
}

/// 卡片自身的封面不是图片附件；只允许用户明确打开协议已知的两个官方图源。
pub fn feed_cover_target(msg: &Message) -> Option<reqwest::Url> {
    if msg.hidden
        || msg.system
        || msg.recalled()
        || msg.visibility.flash
        || msg.visibility.deleted
        || !msg.images.is_empty()
        || msg.forward.is_some()
    {
        return None;
    }
    let code = msg.code.as_ref()?;
    let parsed;
    let code = if let Some(raw) = code.as_str() {
        parsed = serde_json::from_str::<serde_json::Value>(raw).ok()?;
        &parsed
    } else {
        code
    };
    let raw = code.pointer("/meta/feed/cover")?.as_str()?;
    let remote = crate::media::Remote::parse(raw)?;
    let url = content::target(remote.source_url())?;
    (url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some("qungz.photo.store.qq.com" | "channel.qpic.cn")
        ))
    .then_some(url)
}

fn show_feed_cover(ui: &mut Ui<'_>, actions: &Actions<'_>, disable_links: bool) {
    if actions.hide_images || disable_links {
        return;
    }
    let msg = actions.message;
    if let Some(url) = feed_cover_target(msg) {
        let label = url.as_str();
        let key = ("url", msg.id, label);
        if ui
            .button("打开卡片封面")
            .small()
            .ghost()
            .disabled(!actions.body_interactive())
            .clicked()
        {
            ui.open_dialog(key);
        }
        if ui.is_dialog_open(key) {
            body::link_dialog(ui, msg.id, label, &url);
        }
    }
}

fn struct_card_preview(
    code: &serde_json::Value,
) -> Option<(String, Option<String>, Option<String>)> {
    let parsed = match code {
        serde_json::Value::String(s) => serde_json::from_str::<serde_json::Value>(s).ok(),
        other => Some(other.clone()),
    };
    if let Some(v) = parsed {
        let title = v
            .pointer("/meta/detail/title")
            .or_else(|| v.pointer("/meta/news/title"))
            .or_else(|| v.get("prompt"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let desc = v
            .pointer("/meta/detail/desc")
            .or_else(|| v.pointer("/meta/news/desc"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let source = v
            .pointer("/meta/detail/source")
            .or_else(|| v.pointer("/meta/news/tag"))
            .or_else(|| v.get("app"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(title) = title {
            return Some((title, desc, source));
        }
    }
    if let Some(xml) = code.as_str()
        && let Ok(doc) = roxmltree::Document::parse(xml)
    {
        let title = doc
            .descendants()
            .find(|n| n.has_tag_name("title"))
            .and_then(|n| n.text())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)?;
        let desc = doc
            .descendants()
            .find(|n| n.has_tag_name("summary"))
            .and_then(|n| n.text())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        return Some((title, desc, Some("XML 卡片".into())));
    }
    None
}
