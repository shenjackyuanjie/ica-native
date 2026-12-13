use chrono::{Datelike, Local};
use cpui::{Bitmap, Color, CursorIcon, IconName, Ui};

use super::{
    actions::{Action, Actions},
    body, content,
    media::Photo,
};
use crate::{
    model::Message,
    preferences::{Density, Reading},
    shell::AvatarShape,
};

pub struct Options {
    pub width: f32,
    pub reading: Reading,
    pub bubble_color: Color,
    pub joined: bool,
    pub voice_stage: Option<crate::voice::PlayStage>,
}

pub fn show(
    ui: &mut Ui<'_>,
    opts: Options,
    avatar: Option<Bitmap>,
    photo: Photo<'_>,
    mut actions: Actions<'_>,
) -> Option<Action> {
    let Options {
        width,
        reading,
        bubble_color,
        joined,
        voice_stage,
    } = opts;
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
                        .disabled(revealing)
                        .clicked()
                    {
                        actions.pending = Some(Action::Reveal);
                    }
                }
                if !msg.time.is_empty() {
                    ui.text(timestamp(msg)).muted().text_size(11);
                }
            });
        return actions.pending;
    }
    let width = width
        - if actions.selection.active() {
            44.0
        } else {
            0.0
        };
    let compact = reading.density.compact();
    let plain = reading.density == Density::Plain;
    let narrow = width < 480.0 || compact;
    let inset = if narrow { 10.0 } else { 22.0 };
    let size = if narrow { 30.0 } else { 36.0 };
    let cap = (width - 2.0 * inset - if compact { 0.0 } else { size + 12.0 })
        .min(width * 0.78)
        .clamp(80.0, 640.0);
    let padding = if plain {
        1
    } else if compact {
        3
    } else {
        8
    };
    let extra = if joined {
        0
    } else {
        u32::from(reading.extra_gap.min(24))
    };
    ui.row()
        .w_fill()
        .px(inset)
        .pt(if joined { 1 } else { padding + extra })
        .pb(padding)
        .gap(if plain { 7 } else { 10 })
        .items_start()
        .when(msg.mine && !plain, |row| row.justify_end())
        .children(|ui| {
            actions.selection.checkbox(ui, msg);
            if plain {
                plain_row(ui, &mut actions, reading, joined, width);
                return;
            }
            if !compact && !msg.mine {
                sender(
                    ui,
                    &mut actions,
                    avatar.clone(),
                    size,
                    joined,
                    reading.avatar_shape,
                );
            }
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
                    bubble(
                        ui,
                        &mut actions,
                        cap,
                        reading,
                        bubble_color,
                        voice_stage,
                        photo,
                    );
                    reactions_bar(ui, &mut actions, cap);
                });
            if joined && !msg.mine {
                actions.more(ui);
            }
            if !compact && msg.mine {
                sender(ui, &mut actions, avatar, size, joined, reading.avatar_shape);
            }
        });
    actions.pending
}

// 时间、作者、正文和操作各占一列。附件仅显示文字，不创建缩略图或触发图片请求。
fn plain_row(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    reading: Reading,
    joined: bool,
    width: f32,
) {
    let msg = actions.message;
    let tr = crate::i18n::text(ui);
    let stamp = timestamp(msg);
    ui.text(&msg.time)
        .text_size(12)
        .tabular_nums(true)
        .muted()
        .tooltip(stamp);
    let author_width = (width * 0.18).clamp(48.0, 104.0);
    ui.column().w(author_width).children(|ui| {
        if !joined {
            let ink = ui.theme().accent;
            ui.text(&msg.author)
                .font_semibold()
                .text_color(ink)
                .truncate()
                .tooltip(&msg.author);
        }
    });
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
    actions.more(ui);
}

fn message_text(ui: &mut Ui<'_>, actions: &mut Actions<'_>, reading: Reading) {
    if let Some(id) = body::show(ui, actions.message, actions.group, reading, |ui, target| {
        actions.context(ui, target, None)
    }) {
        actions.pending = Some(Action::Profile(id));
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
    let (_, avatar) = ui.row().size(size, size).children_with_response(|ui| {
        shape.show(ui, &msg.avatar, msg.color, size, image.as_ref());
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

fn bubble(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    cap: f32,
    reading: Reading,
    color: Color,
    voice_stage: Option<crate::voice::PlayStage>,
    photo: Photo<'_>,
) {
    let msg = actions.message;
    let theme = ui.theme();
    let compact = reading.density.compact();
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
            if !msg.downloads.is_empty() {
                attachments_card(ui, actions, voice_stage);
            } else if let Some(file) = &msg.file {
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
            if let Some(game) = game_badge(msg) {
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
            } else if !msg.text.is_empty()
                && (msg.forward.is_none() || msg.text.trim() != "[合并转发]")
            {
                message_text(ui, actions, reading);
            }
        });
    actions.context(ui, &card, None);
}

fn attachments_card(
    ui: &mut Ui<'_>,
    actions: &mut Actions<'_>,
    voice_stage: Option<crate::voice::PlayStage>,
) {
    let msg = actions.message;
    let theme = ui.theme();
    for (slot, dl) in msg.downloads.iter().enumerate() {
        let kind = dl.file_type.to_ascii_lowercase();
        let name = dl.name.as_deref().unwrap_or("附件");
        let lower_name = name.to_ascii_lowercase();
        let is_audio = kind.starts_with("audio/")
            || kind == "record"
            || kind == "audio"
            || [".amr", ".silk", ".mp3", ".wav", ".ogg", ".flac", ".m4a"]
                .iter()
                .any(|ext| lower_name.ends_with(ext));
        let is_video = kind.starts_with("video/")
            || kind == "video"
            || [".mp4", ".mov", ".mkv", ".webm", ".avi", ".flv"]
                .iter()
                .any(|ext| lower_name.ends_with(ext));

        if is_audio {
            let (btn_label, icon) = match voice_stage {
                Some(crate::voice::PlayStage::Loading) => ("加载中…", IconName::Loader),
                Some(crate::voice::PlayStage::Playing) => ("暂停语音", IconName::Pause),
                Some(crate::voice::PlayStage::Paused) => ("继续播放", IconName::Play),
                _ => ("播放语音", IconName::Play),
            };
            ui.row()
                .w_fill()
                .p(6)
                .gap(8)
                .rounded(8)
                .bg(theme.muted)
                .items_center()
                .children(|ui| {
                    if ui.button(btn_label).icon(icon).outline().small().clicked() {
                        actions.pending = Some(Action::PlayVoice(dl.url.clone()));
                    }
                    ui.text(name).text_sm().muted().truncate();
                });
            continue;
        }

        let size_hint = dl
            .size
            .filter(|&s| s > 0)
            .map(|s| {
                if s >= 1024 * 1024 {
                    format!("{:.1} MiB", s as f64 / (1024.0 * 1024.0))
                } else {
                    format!("{} KiB", (s as u64).div_ceil(1024))
                }
            })
            .unwrap_or_default();

        ui.column()
            .w_fill()
            .p(6)
            .gap(4)
            .rounded(8)
            .bg(theme.muted)
            .children(|ui| {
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
                    if is_video && ui.button("详情/播放").outline().small().clicked() {
                        actions.pending = Some(Action::OpenVideo(slot));
                    }
                    if ui.button("下载").outline().small().clicked() {
                        actions.pending = Some(Action::DownloadFile(slot));
                    }
                    if ui.button("另存为").ghost().small().clicked() {
                        actions.pending = Some(Action::SaveFileAs(slot));
                    }
                    if !dl.url.is_empty() && ui.button("复制链接").ghost().small().clicked() {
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
            let emoji = crate::message_ops::dialogs::reaction_label(&r.id, r.kind);
            let label = format!("{emoji} {}", r.count);
            ui.key(("react", msg.id, i), |ui| {
                let btn = ui.button(label).small();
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
