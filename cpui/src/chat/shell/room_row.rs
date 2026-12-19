//! 单个会话行：头像叠层、发言人、摘要、时间与未读数。

use cpui::{IconName, Theme, Ui};

use crate::app::i18n::Text;
use crate::chat::groups;
use crate::chat::shell::sidebar::counter;
use crate::chat::shell::{assistant, preview, room_avatar_with_speaker};
use crate::model::{Chat, Room};

/// `mention_only` 用于群助手行：普通消息不计入浮出的未读数，只保留提及。
pub fn room_row(
    ui: &mut Ui<'_>,
    chat: &Chat,
    index: usize,
    height: f32,
    mention_only: bool,
) -> cpui::Response {
    let tr = crate::app::i18n::text(ui);
    let room = &chat.rooms[index];
    let latest = room.latest();
    let selected = chat.main_room_index() == Some(index);
    let reading = chat.preferences.reading();
    let name = groups::room_name(room, reading.clean_group_names);
    let compact = reading.density.compact();
    let hide_previews = chat.preferences.hide_previews;
    let t = ui.theme();
    let accent = if selected { t.accent } else { t.foreground };
    let colors = chat.preferences.colors(t);
    let background = if selected {
        colors.selected
    } else {
        colors.sidebar
    };
    ui.row()
        .fill()
        .mx(9)
        .my(2)
        .rounded(10)
        .bg(background)
        .hover(|s| s.bg(background.mix(t.accent, 0.065)))
        .active(|s| s.bg(background.mix(t.accent, 0.12)))
        .children(|ui| {
            if selected {
                ui.row()
                    .absolute()
                    .left(0)
                    .top((height - 26.) / 2.)
                    .size(3, 26)
                    .rounded_full()
                    .bg(t.accent);
            }
            ui.row().fill().px(11).gap(11).children(|ui| {
                room_avatar_with_speaker(
                    ui,
                    chat,
                    room,
                    latest,
                    background,
                    if compact { 34. } else { 42. },
                );
                ui.column()
                    .w_fill()
                    .gap(if compact { 1 } else { 5 })
                    .children(|ui| {
                        ui.row().w_fill().gap(5).children(|ui| {
                            ui.text(name.as_ref())
                                .truncate()
                                // 与原版 RoomEntry 对齐：会话名 16px 粗体。
                                .text_size(16)
                                .font_bold()
                                .text_color(accent);
                            ui.spacer();
                            if room.pinned {
                                ui.icon(IconName::Pin)
                                    .size(13)
                                    .text_color(t.muted_foreground);
                            }
                            if room.muted {
                                ui.icon(IconName::BellOff)
                                    .size(13)
                                    .text_color(t.muted_foreground);
                            }
                            if let Some(time) = preview::time(latest, room.activity_ms) {
                                ui.text(time)
                                    .muted()
                                    // 原版时间戳为 11px。
                                    .text_size(11)
                                    .tabular_nums(true)
                                    .layout_priority(1.0);
                            }
                        });
                        ui.row().w_fill().gap(5).h(20).children(|ui| {
                            let draft = !selected && !room.draft.is_empty();
                            if draft {
                                ui.text(tr.shell_draft).text_color(t.danger).text_sm();
                            }
                            if room.unread > 0
                                && !assistant::blocked(room)
                                && (room.at_me || room.at_all && !reading.mute_all)
                            {
                                ui.text(if room.at_me {
                                    tr.shell_at_me
                                } else {
                                    tr.shell_at_all
                                })
                                .text_sm()
                                .text_color(t.danger);
                            }
                            // 草稿和隐藏预览不带发言人；群聊正文前置发言人名，只给名字着色。
                            let (speaker, summary) = if hide_previews {
                                (None, room_kind(room, tr).to_owned())
                            } else if draft && room.draft.text.trim().is_empty() {
                                (None, tr.shell_attachment.to_owned())
                            } else if draft {
                                (None, preview::excerpt(&room.draft.text))
                            } else {
                                (
                                    preview::speaker(latest, room.group),
                                    preview::summary(latest, &room.subtitle, tr),
                                )
                            };
                            ui.rich_text::<()>(|run| {
                                if let Some(speaker) = &speaker {
                                    // CPUI 0.4.0 会把相邻非 ASCII、同字体的富文本分段合并排版，
                                    // 却又把每段叠画到组首（上游 #534）。让发言人使用等宽数字，
                                    // 与摘要的字体区别开，避免两段被合并；只影响发言人中的数字。
                                    run.text(speaker).tabular_nums(true).text_color(t.accent);
                                }
                                run.text(&summary).tabular_nums(false).muted();
                            })
                            // 原版摘要为 12px。
                            .text_size(12)
                            .truncate()
                            .w_fill();
                            let surfaced = if mention_only {
                                assistant::mentions(room, reading.mute_all)
                            } else {
                                room.unread > 0 && !assistant::blocked(room)
                            };
                            if surfaced {
                                counter(ui, room.unread, room.muted);
                            }
                        });
                    });
            });
            // 将单个键盘和指针目标置于内容之上，避免摘要文字截获点击。
            ui.with_theme(
                Theme {
                    control_height: height,
                    ..t
                },
                |ui| {
                    ui.button("")
                        .link()
                        .absolute()
                        .inset(0)
                        .aria_label(name.as_ref())
                        .aria_description(format_args!("{} {}", room.unread, tr.unread_suffix))
                        .response()
                },
            )
        })
}

pub fn room_kind(room: &Room, tr: &Text) -> &'static str {
    if room.group {
        tr.room_group
    } else {
        tr.room_private
    }
}
