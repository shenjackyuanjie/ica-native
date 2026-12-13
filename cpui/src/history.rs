//! 消息按稳定键虚拟化，CPUI 负责当前列表的变高测量、前插锚定和贴底。

mod card;
mod media;
#[cfg(test)]
#[path = "history/tests/history.rs"]
mod tests;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use cpui::{IconName, Response, Ui};

use crate::{
    model::{Chat, Room},
    viewer::Origin,
    windows,
};

#[derive(Default)]
pub struct History {
    positions: HashMap<i64, Position>,
    images: media::Images,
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
    fn after_layout(&mut self, ui: &mut Ui<'_>, list: &Response, room: &mut Room) {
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
            return;
        }
        if matches!(jump, Some(Jump::End)) {
            ui.scroll_to_end(list);
        } else if !ui.is_scrolled_to_end(list) {
            let (index, offset) = ui.top_row(list);
            self.anchor = room.messages.get(index).map(|m| (m.id, offset));
            if !jump_button(ui, room.unread) {
                return;
            }
            ui.scroll_to_end(list);
        }
        self.anchor = None;
        room.unread = 0;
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

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(room_index) = windows::index(chat, ui.window()) else {
        return;
    };
    let room = &mut chat.rooms[room_index];
    let mut load = false;
    let mut reply = None;
    let mut request = None;
    ui.key(("messages", room.id), |ui| {
        ui.column().fill().children(|ui| {
            if room.messages.is_empty() {
                ui.column().fill().center().gap(10).children(|ui| {
                    ui.text("还没有消息").muted();
                    if room.has_older {
                        load = older(ui, room.loading);
                    }
                });
                return;
            }
            let history = &mut chat.history;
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
                    ui.column()
                        .w_fill()
                        .when(
                            highlighted == Some(message.id) || room.selection.selected(message.id),
                            |row| row.bg(highlight),
                        )
                        .children(|ui| {
                            // 按钮属于首条消息。前插后以等高分界替代，消息正文不会上跳。
                            if pos.page_starts.contains(&message.id) {
                                ui.row().w_fill().h(44).center().children(|ui| {
                                    if index == 0 && room.has_older {
                                        load = older(ui, room.loading);
                                    } else {
                                        let label = if index == 0 {
                                            "已到最早消息"
                                        } else {
                                            "以上是更早的消息"
                                        };
                                        ui.text(label).muted().text_sm();
                                    }
                                });
                            }
                            if card::show(
                                ui,
                                message,
                                width,
                                media::Photo {
                                    origin: Origin {
                                        account: room.account,
                                        room: room.id,
                                        message: message.id,
                                    },
                                    request: &mut request,
                                    images: &mut history.images,
                                    viewer: &mut chat.viewer,
                                },
                                &mut room.selection,
                            ) {
                                reply = Some(index);
                            }
                        });
                });

            pos.after_layout(ui, &list, room);
        });
    });
    if let Some(index) = reply {
        room.reply = Some(room.messages[index].as_reference());
        *windows::focus(chat, ui.window()) = true;
    }
    if let Some((message_id, slot)) = request {
        chat.load_picture(room_index, message_id, slot);
    }
    if load {
        chat.load_older_at(room_index);
    }
}

fn older(ui: &mut Ui<'_>, loading: bool) -> bool {
    ui.button("加载更早消息")
        .icon(IconName::ArrowUp)
        .small()
        .ghost()
        .loading(loading)
        .disabled(loading)
        .clicked()
}

fn jump_button(ui: &mut Ui<'_>, unread: usize) -> bool {
    let label = if unread > 0 {
        format!("{unread} 条新消息")
    } else {
        "回到底部".to_owned()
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
