//! 消息按稳定键虚拟化，CPUI 负责当前列表的变高测量、前插锚定和贴底。

mod actions;
mod body;
mod card;
mod content;
mod media;
#[cfg(test)]
#[path = "history/tests/history.rs"]
mod tests;

pub use media::Images;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use cpui::{IconName, Response, Ui};

use crate::{
    model::{Chat, Message, Room},
    preferences::Density,
    viewer::Origin,
    windows,
};

#[derive(Default)]
pub struct History {
    positions: HashMap<i64, Position>,
    images: Images,
}

#[derive(Default)]
struct Position {
    // 离开会话后 CPUI 释放列表。只保存脱离底部时的消息键和行内偏移。
    anchor: Option<(u64, f32)>,
    page_starts: HashSet<u64>,
    jump: Option<Jump>,
    highlight: Option<(u64, Duration)>,
}

enum Jump {
    End,
    Message(u64),
}

impl History {
    pub fn invalidate_images(&mut self) {
        self.images.prune();
    }

    pub fn jump_to_end(&mut self, room_id: i64) {
        self.positions.entry(room_id).or_default().jump = Some(Jump::End);
    }

    pub fn jump_to_message(&mut self, room_id: i64, message_id: u64) {
        self.positions.entry(room_id).or_default().jump = Some(Jump::Message(message_id));
    }
}

impl Position {
    fn after_layout(&mut self, ui: &mut Ui<'_>, list: &Response, room: &Room) -> bool {
        // 只在检索跳转或重建列表时查找消息；日常滚动不扫描整个会话。
        let jump = self.jump.take();
        let target = match jump {
            Some(Jump::Message(id)) => Some((id, 0.0)),
            None if ui.scroll_metrics(list).is_none() => self.anchor,
            _ => None,
        };
        if let Some((id, offset)) = target
            && let Some(index) = room.messages.iter().position(|m| m.id == id)
        {
            ui.set_top_row(list, index, offset);
            return false;
        }
        if matches!(jump, Some(Jump::End)) {
            ui.scroll_to_end(list);
        } else if !ui.is_scrolled_to_end(list) {
            let (index, offset) = ui.top_row(list);
            self.anchor = room.messages.get(index).map(|m| (m.id, offset));
            if !jump_button(ui, room.unread) {
                return false;
            }
            ui.scroll_to_end(list);
        }
        self.anchor = None;
        ui.window_focused() && room.unread > 0 && !room.manual_unread
    }

    fn highlight(&mut self, ui: &mut Ui<'_>) -> Option<u64> {
        if let Some(Jump::Message(id)) = self.jump {
            self.highlight = Some((id, ui.elapsed() + Duration::from_millis(1600)));
        }
        let (id, until) = self.highlight?;
        if until > ui.elapsed() {
            ui.request_repaint_after(until - ui.elapsed());
            Some(id)
        } else {
            self.highlight = None;
            None
        }
    }
}

/// 只改变相邻行的排版，保留每条消息的稳定键、选择、跳转和菜单。
fn continues(previous: &Message, current: &Message) -> bool {
    if current.sender_id <= 1
        || previous.sender_id != current.sender_id
        || previous.mine != current.mine
        || previous.author != current.author
        || previous.hidden
        || previous.system
        || current.hidden
        || current.system
        || current.quote.is_some()
        || current.quote_id.is_some()
        || previous.timestamp_ms <= 0
        || current.timestamp_ms < previous.timestamp_ms
        || current.timestamp_ms - previous.timestamp_ms > 5 * 60 * 1000
    {
        return false;
    }
    let day = |ms| {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|time| time.with_timezone(&chrono::Local).date_naive())
    };
    day(previous.timestamp_ms).is_some_and(|date| Some(date) == day(current.timestamp_ms))
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::i18n::text(ui);
    let Some(room_index) = windows::index(chat, ui.window()) else {
        return;
    };
    let room = &mut chat.rooms[room_index];
    let reading = chat.preferences.reading();
    let colors = chat.preferences.colors(ui.theme());
    let mut load = false;
    let mut mark_read = false;
    let mut command = None;
    let mut request = None;
    ui.key(("messages", room.id), |ui| {
        ui.column().fill().children(|ui| {
            if room.messages.is_empty() {
                ui.column().fill().center().gap(10).children(|ui| {
                    ui.text(tr.history_empty).muted();
                    if room.has_older {
                        load = older(ui, room.loading);
                    }
                });
                return;
            }
            let history = &mut chat.history;
            let active_voice = chat.voice.playback.as_ref().and_then(|pb| match pb.target {
                crate::voice::PlayTarget::Message(acc, rid, mid)
                    if acc == room.account && rid == room.id =>
                {
                    Some((mid, pb.stage))
                }
                _ => None,
            });
            let pos = history.positions.entry(room.id).or_default();
            pos.page_starts.insert(room.messages[0].id);
            let highlighted = pos.highlight(ui);
            let highlight = ui.theme().accent.alpha(0.15);
            let width = ui.available_width();
            let list = ui
                .list(room.messages.len())
                .estimated_row_height(96)
                .fill()
                .stick_to_end()
                .row_key(|index| room.messages[index].id)
                .show(|ui, index| {
                    let message = &room.messages[index];
                    let voice_stage =
                        active_voice.and_then(|(mid, stage)| (mid == message.id).then_some(stage));
                    let page_start = pos.page_starts.contains(&message.id);
                    let joined = reading.merge
                        && !page_start
                        && index > 0
                        && continues(&room.messages[index - 1], message);
                    let avatar = if reading.density == Density::Comfortable
                        && !joined
                        && !chat.preferences.hide_avatars
                        && !message.system
                        && !message.hidden
                        && message.sender_id > 0
                        && chat
                            .bridge
                            .as_ref()
                            .is_none_or(|bridge| bridge.can_dispatch(room))
                    {
                        crate::media::avatars::lookup(
                            chat.bridge.as_ref(),
                            room.account,
                            message.sender_id,
                            false,
                        )
                    } else {
                        None
                    };
                    ui.column()
                        .w_fill()
                        .when(
                            highlighted == Some(message.id) || room.selection.selected(message.id),
                            |row| row.bg(highlight),
                        )
                        .children(|ui| {
                            // 按钮属于首条消息。前插后以等高分界替代，消息正文不会上跳。
                            if page_start {
                                ui.row().w_fill().h(44).center().children(|ui| {
                                    if index == 0 && room.has_older {
                                        load = older(ui, room.loading);
                                    } else {
                                        let label = if index == 0 {
                                            tr.history_start
                                        } else {
                                            tr.history_earlier
                                        };
                                        ui.text(label).muted().text_sm();
                                    }
                                });
                            }
                            if let Some(action) = card::show(
                                ui,
                                card::Options {
                                    width,
                                    reading,
                                    bubble_color: if message.mine {
                                        colors.sent
                                    } else {
                                        colors.received
                                    },
                                    joined,
                                    voice_stage,
                                },
                                avatar,
                                media::Photo {
                                    messages: &room.messages,
                                    origin: Origin {
                                        account: room.account,
                                        room: room.id,
                                        message: message.id,
                                    },
                                    request: &mut request,
                                    images: &mut history.images,
                                    viewer: &mut chat.viewer,
                                },
                                actions::Actions {
                                    message,
                                    selection: &mut room.selection,
                                    group: room.group,
                                    hide_images: chat.preferences.hide_images
                                        || reading.density == Density::Plain,
                                    pending: None,
                                },
                            ) {
                                command = Some((index, action));
                            }
                        });
                });

            mark_read = pos.after_layout(ui, &list, room);
            chat.viewer.finish_list(ui, &list);
        });
    });
    if mark_read && let Err(error) = crate::shell::mark_read(chat, room_index) {
        chat.status = error.into();
    }
    if let Some((row, action)) = command {
        actions::handle(ui, chat, room_index, row, action);
    }
    if let Some((message_id, slot)) = request {
        chat.load_picture(room_index, message_id, slot);
    }
    if load {
        chat.load_older_at(room_index);
    }
}

fn older(ui: &mut Ui<'_>, loading: bool) -> bool {
    ui.button(crate::i18n::text(ui).history_load)
        .icon(IconName::ArrowUp)
        .small()
        .ghost()
        .loading(loading)
        .disabled(loading)
        .clicked()
}

fn jump_button(ui: &mut Ui<'_>, unread: usize) -> bool {
    let tr = crate::i18n::text(ui);
    let label = if unread > 0 {
        tr.message_count(unread)
    } else {
        tr.history_bottom.to_owned()
    };
    ui.row()
        .absolute()
        .right(18)
        .bottom(12)
        .rounded_md()
        .shadow_md()
        .children(|ui| {
            let button = ui.button(label).small().icon(IconName::ArrowDown);
            if unread > 0 {
                button.primary()
            } else {
                button.outline()
            }
            .clicked()
        })
}
