//! 单个会话行：头像叠层、发言人、摘要、时间与未读数。

use cpui::{Color, IconName, Theme, Ui};

use crate::app::i18n::Text;
use crate::chat::groups;
use crate::chat::shell::sidebar::counter;
use crate::chat::shell::{AvatarShapeUi, ChatColors, assistant, preview, room_avatar_with_speaker};
use crate::model::{Chat, Room};
use crate::preferences::{Display, Reading, RoomListDensity, title_weight};

pub fn height(density: RoomListDensity) -> f32 {
    match density {
        RoomListDensity::Comfortable => 66.,
        RoomListDensity::Compact => 54.,
    }
}

/// `mention_only` 用于群助手行：普通消息不计入浮出的未读数，只保留提及。
pub fn room_row(ui: &mut Ui<'_>, chat: &Chat, index: usize, mention_only: bool) -> cpui::Response {
    let room = &chat.rooms[index];
    Row {
        room,
        selected: chat.main_room_index() == Some(index),
        display: chat.preferences.display_preview(),
        reading: chat.preferences.reading(),
        hide_previews: chat.preferences.hide_previews,
        colors: &chat.preferences.colors(ui.theme()),
        mention_only,
    }
    .show(ui, true, |ui, background, size| {
        room_avatar_with_speaker(ui, chat, room, room.latest(), background, size);
    })
    .expect("交互会话行提供点击目标")
}

struct Row<'a> {
    room: &'a Room,
    selected: bool,
    display: Display,
    reading: Reading,
    hide_previews: bool,
    colors: &'a ChatColors,
    mention_only: bool,
}

impl Row<'_> {
    fn show(
        self,
        ui: &mut Ui<'_>,
        interactive: bool,
        avatar: impl FnOnce(&mut Ui<'_>, Color, f32),
    ) -> Option<cpui::Response> {
        let Row {
            room,
            selected,
            display,
            reading,
            hide_previews,
            colors,
            mention_only,
        } = self;
        let tr = crate::app::i18n::text(ui);
        let latest = room.latest();
        let name = groups::room_name(room, reading.clean_group_names);
        let density = reading.room_list_density();
        let compact = density == RoomListDensity::Compact;
        let height = height(density);
        let t = ui.theme();
        let accent = if selected { t.accent } else { t.foreground };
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
            .when(interactive, |row| {
                row.hover(|s| s.bg(background.mix(t.accent, 0.065)))
                    .active(|s| s.bg(background.mix(t.accent, 0.12)))
            })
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
                    avatar(ui, background, if compact { 34. } else { 42. });
                    ui.column()
                        .w_fill()
                        .gap(if compact { 1 } else { 5 })
                        .children(|ui| {
                            ui.row().w_fill().gap(5).children(|ui| {
                                ui.text(name.as_ref())
                                    .truncate()
                                    // 基准字号与原版 RoomEntry 对齐。
                                    .text_size(16)
                                    .font_weight(title_weight(display.room_title_weight))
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
                                        .text_size(u32::from(display.room_time_size()))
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
                                    .text_color(t.danger)
                                    .tooltip("打开会话后跳到最近一条 @我 消息");
                                }
                                // 草稿和隐藏预览不带发言人；群聊正文前置发言人名，只给名字着色。
                                let (speaker, summary) = if hide_previews {
                                    (None, preview::Summary::plain(room_kind(room, tr)))
                                } else if draft && room.draft.text.trim().is_empty() {
                                    (None, preview::Summary::plain(tr.shell_attachment))
                                } else if draft {
                                    (None, preview::excerpt(&room.draft.text))
                                } else {
                                    (
                                        preview::speaker(latest, room.group, tr),
                                        preview::summary(latest, &room.subtitle, tr),
                                    )
                                };
                                summary.show(ui, speaker.as_deref());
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
                interactive.then(|| {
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
                                .aria_description(format_args!(
                                    "{} {}",
                                    room.unread, tr.unread_suffix
                                ))
                                .response()
                        },
                    )
                })
            })
    }
}

/// 偏好草稿中的会话行：共享实际布局与主题，不读取真实聊天或头像。
pub fn list_preview(
    ui: &mut Ui<'_>,
    display: Display,
    reading: Reading,
    hide_previews: bool,
    colors: &ChatColors,
) {
    let tr = crate::app::i18n::text(ui);
    let row_height = height(reading.room_list_density()) + 4.;
    for (name, subtitle, group, selected, color) in [
        (
            tr.preferences_room_list_sample_group,
            tr.preferences_room_list_sample_message,
            true,
            true,
            0x4789af,
        ),
        (
            tr.preferences_room_list_sample_friend,
            tr.preferences_room_list_sample_reply,
            false,
            false,
            0x9678bd,
        ),
    ] {
        let room = Room {
            name: name.to_owned(),
            subtitle: subtitle.to_owned(),
            avatar: name.chars().take(1).collect(),
            color,
            group,
            unread: if selected { 0 } else { 2 },
            ..Room::default()
        };
        ui.row().w_fill().h(row_height).children(|ui| {
            let _ = Row {
                room: &room,
                selected,
                display,
                reading,
                hide_previews,
                colors,
                mention_only: false,
            }
            .show(ui, false, |ui, _, size| {
                reading
                    .avatar_shape
                    .show(ui, &room.avatar, room.color, size, None);
            });
        });
    }
}

pub fn room_kind(room: &Room, tr: &Text) -> &'static str {
    if room.group {
        tr.room_group
    } else {
        tr.room_private
    }
}
