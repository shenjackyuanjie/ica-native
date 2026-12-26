//! 消息操作、多选批量处理、延时撤回、编辑重发、转发、互动与结构化卡片。

pub mod dialogs;
pub mod events;

mod edit;
mod interact;
mod menu;
mod recall;
mod repeat;
mod save;
mod share;
#[cfg(test)]
mod tests;

pub use edit::{begin_edit, begin_edit_room, edit_mode, editable_source, submit_edit};
pub use interact::{
    open_reaction, send_dice, send_poke, send_rps, send_shake, send_superface, toggle_reaction,
};
pub use menu::show;
pub use recall::{
    execute_delete_ids, hide_revealed_recall, mark_unread, recall_one, request_delete_one,
    request_recall_one, reveal_recalled, schedule_recall, set_hidden,
};
pub use repeat::show_batch as show_repeats;
pub use repeat::{plus_one, poll as poll_repeats};
pub use share::{open_forward, open_raw_card, open_source};

use std::collections::HashSet;
use std::fmt::Write as _;
use std::time::Instant;

use cpui::Ui;

use crate::ica::{BridgeEvent, IcaCommand, types::message::DeleteMessage};
use crate::model::{Chat, Message, Room};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Recall,
    Hide,
    Reveal,
    Edit,
}

pub struct DelayedRecall {
    pub local_id: u64,
    pub remote_id: String,
    pub deadline: Instant,
    pub preview: String,
}

#[derive(Default)]
pub struct Selection {
    pub ids: HashSet<u64>,
    pub extra: events::ExtraState,
    pub dialog: Option<dialogs::ConfirmDialog>,
    pub delayed: Vec<DelayedRecall>,
    pub forward: Option<dialogs::ForwardDialog>,
    pub raw_card: Option<dialogs::RawCardDialog>,
    pub source: Option<dialogs::SourceDialog>,
    pub reaction: Option<dialogs::ReactionDialog>,
    pub save_image: Option<(u64, usize)>,
    pub repeat_picture: Option<repeat::Pending>,
    pub repeat_batch: Option<repeat::Batch>,
    pub repeat_notice: Option<(cpui::Window, usize, usize)>,
}

impl Selection {
    pub fn active(&self) -> bool {
        !self.ids.is_empty()
    }

    pub fn selected(&self, id: u64) -> bool {
        self.ids.contains(&id)
    }

    pub fn toggle(&mut self, id: u64) {
        if !self.ids.remove(&id) {
            self.ids.insert(id);
        }
    }

    pub fn selectable(message: &Message) -> bool {
        !message.system
            && !message.hidden
            && !message.visibility.flash
            && !message.visibility.deleted
    }

    pub fn ordered(&self, room: &Room) -> Vec<u64> {
        room.messages
            .iter()
            .filter(|message| Self::selectable(message) && self.selected(message.id))
            .map(|message| message.id)
            .collect()
    }

    pub fn repeating_batch(&self) -> bool {
        self.repeat_batch.is_some() || self.repeat_picture.is_some()
    }

    pub fn menu(&mut self, ui: &mut Ui<'_>, message: &Message) {
        if Self::selectable(message) && !self.active() && ui.menu_item("多选").clicked() {
            self.ids.insert(message.id);
        }
    }

    pub fn checkbox(&mut self, ui: &mut Ui<'_>, message: &Message) {
        if !self.active() || !Self::selectable(message) {
            return;
        }
        let mut selected = self.selected(message.id);
        let name = format!("选择消息：{} {}", message.author, message.time);
        let response = ui.checkbox(&mut selected, "").aria_label(name).response();
        // 鼠标点击复选框也由消息列表统一判为点选或框选；保留键盘和触屏。
        if response.changed() && (!response.released() || ui.input().touch) {
            self.toggle(message.id);
        }
    }

    fn transcript(&self, messages: &[Message]) -> String {
        let mut text = String::new();
        for m in messages {
            if !Self::selectable(m) || !self.selected(m.id) {
                continue;
            }
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&m.author);
            text.push(' ');
            text.push_str(&m.time);
            if m.images.len() > 1 {
                let _ = write!(text, "\n[{} 张图片]", m.images.len());
            } else if !m.images.is_empty() {
                text.push_str("\n[图片]");
            }
            if let Some(name) = &m.file {
                text.push_str("\n[文件] ");
                text.push_str(name);
            }
            if !m.text.is_empty() {
                text.push('\n');
                text.push_str(&m.text);
            }
        }
        text
    }
}

pub fn tick(chat: &mut Chat) {
    let now = Instant::now();
    for index in 0..chat.rooms.len() {
        let due: Vec<(u64, String)> = chat.rooms[index]
            .selection
            .delayed
            .iter()
            .filter(|d| d.deadline <= now)
            .map(|d| (d.local_id, d.remote_id.clone()))
            .collect();
        if due.is_empty() {
            continue;
        }
        chat.rooms[index]
            .selection
            .delayed
            .retain(|d| d.deadline > now);
        for (local_id, remote_id) in due {
            if chat.is_read_only() {
                // 只读历史库没有远端撤回通道：只是本地演示的延迟动作，直接忽略。
            } else if chat.is_demo() {
                if let Some(m) = chat.rooms[index]
                    .messages
                    .iter_mut()
                    .find(|m| m.id == local_id)
                {
                    m.mark_recalled(Some(crate::ica::types::message::RecallInfo {
                        time: Some(chrono::Utc::now().timestamp_millis()),
                        operator: "我".into(),
                    }));
                }
                chat.rooms[index].lookup.invalidate();
            } else if !remote_id.is_empty() {
                let remote_room = chat.rooms[index].remote_id;
                chat.submit_to_room(
                    index,
                    IcaCommand::DeleteMessage(DeleteMessage::new(remote_room, remote_id)),
                );
            }
        }
    }
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    events::event(chat, uin, event);
    if event.name() == "addMessage" {
        let payload = event.payload();
        let data = payload.get(0).unwrap_or(payload);
        let raw = data.get("message").unwrap_or(data);
        let is_shake = raw
            .get("content")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|s| s.contains("[窗口抖动]"))
            || raw
                .get("message")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|arr| {
                    arr.iter().any(|el| {
                        el.get("type").and_then(serde_json::Value::as_str) == Some("shake")
                    })
                });
        if is_shake {
            chat.desktop.trigger_shake();
        }
    }
}

pub fn on_reset(chat: &mut Chat, account: usize, _removed: bool) {
    for room in chat.rooms.iter_mut().filter(|room| room.account == account) {
        room.selection.repeat_picture = None;
        room.selection.repeat_batch = None;
        room.selection.repeat_notice = None;
    }
    events::disconnect(chat, account);
}
