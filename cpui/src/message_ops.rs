//! 消息操作、多选批量处理、延时撤回、编辑重发、转发、互动与结构化卡片。

pub mod dialogs;
pub mod events;

#[cfg(test)]
#[path = "message_ops/tests/mod.rs"]
mod tests;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use cpui::{FileDialog, IconName, Shortcut, Ui};
use serde_json::json;

use crate::composer::Editing;
use crate::ica::{
    BridgeEvent, IcaCommand,
    types::message::{DeleteMessage, SendMessage},
};
use crate::model::{Chat, MAX_IMAGE_BYTES, MAX_IMAGES, MAX_TOTAL_BYTES, Message, Reaction, Room};
use crate::windows;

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
    pub save_batch_pending: bool,
}

impl Selection {
    pub fn active(&self) -> bool {
        !self.ids.is_empty()
    }

    pub fn selected(&self, id: u64) -> bool {
        self.ids.contains(&id)
    }

    pub fn menu(&mut self, ui: &mut Ui<'_>, message: &Message) {
        if !message.system && !self.active() && ui.menu_item("多选").clicked() {
            self.ids.insert(message.id);
        }
    }

    pub fn checkbox(&mut self, ui: &mut Ui<'_>, message: &Message) {
        if !self.active() || message.system {
            return;
        }
        let mut selected = self.selected(message.id);
        let name = format!("选择消息：{} {}", message.author, message.time);
        if ui.checkbox(&mut selected, "").aria_label(name).changed() {
            if selected {
                self.ids.insert(message.id);
            } else {
                self.ids.remove(&message.id);
            }
        }
    }

    fn transcript(&self, messages: &[Message]) -> String {
        let mut text = String::new();
        for m in messages {
            if m.system || !self.selected(m.id) {
                continue;
            }
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&m.author);
            text.push(' ');
            text.push_str(&m.time);
            if m.images.len() > 1 {
                text.push_str(&format!("\n[{} 张图片]", m.images.len()));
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

pub fn begin_edit(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index) {
        begin_edit_room(room, message_id);
    }
}

pub fn begin_edit_room(room: &mut Room, message_id: u64) {
    let Some(msg) = room
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system && !m.hidden)
        .cloned()
    else {
        return;
    };
    let text = room
        .selection
        .extra
        .edits
        .remove(&message_id)
        .unwrap_or_else(|| msg.text.clone());
    room.draft.editing = Some(Editing {
        local_id: msg.id,
        remote_id: msg.remote_id,
        sending: false,
    });
    room.draft.text = text;
}

pub fn submit_edit(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(editing) = chat.rooms[index].draft.editing.clone() else {
        return;
    };
    let parts = chat.rooms[index].draft.message_parts();
    let content = parts.text.trim().to_owned();
    if content.is_empty() && parts.images.is_empty() {
        ui.toast("请输入修改后的内容").warning();
        return;
    }

    if chat.bridge.is_none() {
        if let Some(msg) = chat.rooms[index]
            .messages
            .iter_mut()
            .find(|m| m.id == editing.local_id)
        {
            msg.text = content;
            if !parts.images.is_empty() {
                msg.images.extend(parts.images);
            }
            msg.mentions = parts.mentions;
        }
        chat.rooms[index].draft.editing = None;
        chat.rooms[index].draft.text.clear();
        chat.rooms[index].draft.clear_attachments();
        chat.rooms[index].reply = None;
        chat.rooms[index].lookup.invalidate();
        ui.toast("已编辑重发（演示）").success();
        return;
    }

    if editing.remote_id.is_empty() {
        ui.toast("该消息缺少远端 ID，无法编辑重发").warning();
        return;
    }

    let remote_room = chat.rooms[index].remote_id;
    let account_uid = chat.account_uid(chat.rooms[index].account);
    let mut images = Vec::with_capacity(parts.images.len());
    let mut total = 0usize;
    for pic in &parts.images {
        let Some(bytes) = pic.bytes.as_ref() else {
            continue;
        };
        if bytes.len() > MAX_IMAGE_BYTES || total + bytes.len() > MAX_TOTAL_BYTES {
            ui.toast("图片超出大小限制").warning();
            return;
        }
        total += bytes.len();
        let Ok(fmt) = image::guess_format(bytes) else {
            ui.toast("无法识别图片格式").warning();
            return;
        };
        images.push((fmt.to_mime_type().to_owned(), bytes.clone()));
    }
    if images.len() > MAX_IMAGES {
        ui.toast("一次最多附加 9 张图片").warning();
        return;
    }

    let mut outgoing = SendMessage::new(content.clone(), remote_room, None);
    outgoing.set_mentions(&parts.mentions);
    let cmd = IcaCommand::EditAndResendMessage {
        message: outgoing,
        images,
        message_id: editing.remote_id.clone(),
    };
    if chat.send_command(account_uid, cmd) {
        if let Some(ed) = &mut chat.rooms[index].draft.editing {
            ed.sending = true;
        }
        chat.rooms[index].selection.extra.pending.insert(
            editing.remote_id,
            events::Pending {
                local: editing.local_id,
                action: Action::Edit,
                edit: content,
            },
        );
        ui.toast("正在提交编辑重发…");
    } else {
        ui.toast("连接不可用，编辑草稿已保留").warning();
    }
}

pub fn plus_one(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64) {
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system && !m.hidden)
        .cloned()
    else {
        return;
    };
    if chat.bridge.is_some()
        && let Some(raw) = &msg.raw_msg
    {
        let content = match raw {
            serde_json::Value::Array(_) => raw.clone(),
            serde_json::Value::Object(_) => json!([raw]),
            _ => serde_json::Value::Null,
        };
        if !content.is_null() {
            let remote_id = chat.rooms[index].remote_id;
            let account_uid = chat.account_uid(chat.rooms[index].account);
            if chat.send_command(
                account_uid,
                IcaCommand::SendRawMessage {
                    room_id: remote_id,
                    content,
                },
            ) {
                ui.toast("已 +1");
                return;
            }
        }
    }
    let mut clone = msg;
    clone.id = 0;
    clone.remote_id.clear();
    clone.quote = None;
    clone.quote_id = None;
    let saved_reply = chat.rooms[index].reply.take();
    if chat.send_at(index, clone) {
        ui.toast("已 +1");
    } else {
        ui.toast("该消息暂不支持 +1").warning();
    }
    chat.rooms[index].reply = saved_reply;
}

pub fn recall_one(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64) {
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system)
        .cloned()
    else {
        return;
    };
    if chat.bridge.is_none() {
        if let Some(m) = chat.rooms[index]
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
        {
            m.text = "消息已撤回".into();
            m.system = true;
            m.images.clear();
            m.downloads.clear();
            m.forward = None;
            m.file = None;
        }
        chat.rooms[index].lookup.invalidate();
        ui.toast("已撤回消息");
        return;
    }
    if msg.remote_id.is_empty() {
        ui.toast("该消息缺少远端 ID，无法撤回").warning();
        return;
    }
    let remote_room = chat.rooms[index].remote_id;
    let account_uid = chat.account_uid(chat.rooms[index].account);
    let remote_msg = msg.remote_id.clone();
    if chat.send_command(
        account_uid,
        IcaCommand::DeleteMessage(DeleteMessage::new(remote_room, remote_msg.clone())),
    ) {
        chat.rooms[index].selection.extra.pending.insert(
            remote_msg,
            events::Pending {
                local: msg.id,
                action: Action::Recall,
                edit: String::new(),
            },
        );
        ui.toast("已提交撤回请求");
    } else {
        ui.toast("撤回请求发送失败").warning();
    }
}

pub fn schedule_recall(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    message_id: u64,
    delay_secs: u64,
) {
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system && !m.hidden)
        .cloned()
    else {
        return;
    };
    let preview: String = msg.text.chars().take(18).collect();
    chat.rooms[index]
        .selection
        .delayed
        .retain(|d| d.local_id != message_id);
    chat.rooms[index].selection.delayed.push(DelayedRecall {
        local_id: message_id,
        remote_id: msg.remote_id,
        deadline: Instant::now() + Duration::from_secs(delay_secs),
        preview,
    });
    ui.toast(format!("已预约 {delay_secs} 秒后撤回"));
}

pub fn request_delete_one(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.selection.dialog = Some(dialogs::ConfirmDialog {
            local: message_id,
            kind: dialogs::ConfirmKind::DeleteSingle(message_id),
            opening: true,
        });
    }
}

pub fn request_recall_one(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.selection.dialog = Some(dialogs::ConfirmDialog {
            local: message_id,
            kind: dialogs::ConfirmKind::RecallSingle(message_id),
            opening: true,
        });
    }
}

pub fn execute_delete_ids(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, local_ids: &[u64]) {
    if chat.bridge.is_none() {
        let id_set: HashSet<u64> = local_ids.iter().copied().collect();
        chat.rooms[index]
            .messages
            .retain(|m| !id_set.contains(&m.id));
        chat.rooms[index].lookup.invalidate();
        ui.toast(format!("已删除 {} 条消息", id_set.len()));
        return;
    }
    let remote_room = chat.rooms[index].remote_id;
    let account_uid = chat.account_uid(chat.rooms[index].account);
    let remote_ids: Vec<String> = chat.rooms[index]
        .messages
        .iter()
        .filter(|m| local_ids.contains(&m.id) && !m.remote_id.is_empty())
        .map(|m| m.remote_id.clone())
        .collect();
    if remote_ids.is_empty() {
        ui.toast("所选消息缺少远端 ID，无法删除").warning();
        return;
    }
    if chat.send_command(
        account_uid,
        IcaCommand::SocketApiCall {
            event: "removeMessages".into(),
            args: vec![json!({ "roomId": remote_room, "messageIds": remote_ids })],
            expect_ack: true,
        },
    ) {
        chat.rooms[index]
            .selection
            .extra
            .pending_deletes
            .insert(remote_room, remote_ids);
        ui.toast("已提交删除消息请求");
    } else {
        ui.toast("删除消息请求发送失败").warning();
    }
}

pub fn set_hidden(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64, hide: bool) {
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id)
        .cloned()
    else {
        return;
    };
    if chat.bridge.is_none() {
        if let Some(m) = chat.rooms[index]
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
        {
            m.hidden = hide;
        }
        chat.rooms[index].lookup.invalidate();
        ui.toast(if hide {
            "已隐藏消息"
        } else {
            "已恢复显示"
        });
        return;
    }
    if msg.remote_id.is_empty() {
        ui.toast("该消息缺少远端 ID").warning();
        return;
    }
    let remote_room = chat.rooms[index].remote_id;
    let account_uid = chat.account_uid(chat.rooms[index].account);
    let remote_id = msg.remote_id.clone();
    let cmd = if hide {
        IcaCommand::HideMessage {
            room_id: remote_room,
            message_id: remote_id.clone(),
        }
    } else {
        IcaCommand::RevealMessage {
            room_id: remote_room,
            message_id: remote_id.clone(),
        }
    };
    if chat.send_command(account_uid, cmd) {
        chat.rooms[index].selection.extra.pending.insert(
            remote_id,
            events::Pending {
                local: msg.id,
                action: if hide { Action::Hide } else { Action::Reveal },
                edit: String::new(),
            },
        );
        ui.toast(if hide {
            "已提交隐藏请求"
        } else {
            "已提交恢复显示请求"
        });
    } else {
        ui.toast("操作发送失败").warning();
    }
}

pub fn toggle_reaction(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    message_id: u64,
    emoji_id: &str,
    kind: u8,
) {
    let Some(pos) = chat.rooms[index]
        .messages
        .iter()
        .position(|m| m.id == message_id && !m.system && !m.hidden)
    else {
        return;
    };
    let remote_msg = chat.rooms[index].messages[pos].remote_id.clone();
    let existing = chat.rooms[index].messages[pos]
        .reactions
        .iter()
        .position(|r| r.id == emoji_id && r.kind == kind);
    let next_set =
        existing.is_none_or(|idx| !chat.rooms[index].messages[pos].reactions[idx].clicked);

    if chat.bridge.is_some() && !remote_msg.is_empty() {
        let remote_room = chat.rooms[index].remote_id;
        let account_uid = chat.account_uid(chat.rooms[index].account);
        if !chat.send_command(
            account_uid,
            IcaCommand::SocketApiCall {
                event: "setMessageReaction".into(),
                args: vec![json!({
                    "roomId": remote_room,
                    "messageId": remote_msg,
                    "id": emoji_id,
                    "type": kind,
                    "set": next_set,
                })],
                expect_ack: true,
            },
        ) {
            ui.toast("发送表情回应失败").warning();
            return;
        }
    }

    let reactions = &mut chat.rooms[index].messages[pos].reactions;
    if let Some(idx) = existing {
        if next_set {
            reactions[idx].clicked = true;
            reactions[idx].count += 1;
        } else {
            reactions[idx].clicked = false;
            reactions[idx].count = reactions[idx].count.saturating_sub(1);
            if reactions[idx].count == 0 {
                reactions.remove(idx);
            }
        }
    } else if next_set {
        reactions.push(Reaction {
            id: emoji_id.to_owned(),
            kind,
            count: 1,
            clicked: true,
        });
    }
}

pub fn open_reaction(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index)
        && room.messages.iter().any(|m| m.id == message_id)
    {
        room.selection.reaction = Some(dialogs::ReactionDialog {
            local_id: message_id,
            opening: true,
        });
    }
}

pub fn open_forward(chat: &mut Chat, index: usize, ids: Vec<u64>, merged: bool) {
    if let Some(room) = chat.rooms.get_mut(index)
        && !ids.is_empty()
    {
        room.selection.forward = Some(dialogs::ForwardDialog {
            ids,
            merged,
            hide_sender: false,
            query: String::new(),
            targets: HashSet::new(),
            opening: true,
        });
    }
}

pub fn open_raw_card(chat: &mut Chat, index: usize) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.selection.raw_card = Some(dialogs::RawCardDialog {
            kind: dialogs::RawCardKind::Json,
            content: String::new(),
            error: None,
            opening: true,
        });
    }
}

pub fn open_source(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index)
        && let Some(msg) = room.messages.iter().find(|m| m.id == message_id)
    {
        let mut sections = Vec::new();
        if !msg.remote_id.is_empty() {
            sections.push(format!("messageId: {}", msg.remote_id));
        }
        if let Some(code) = &msg.code {
            let formatted = serde_json::to_string_pretty(code).unwrap_or_else(|_| code.to_string());
            sections.push(format!("=== code ===\n{formatted}"));
        }
        if let Some(raw) = &msg.raw_msg {
            let formatted = serde_json::to_string_pretty(raw).unwrap_or_else(|_| raw.to_string());
            sections.push(format!("=== raw_msg ===\n{formatted}"));
        }
        if !msg.text.is_empty() {
            sections.push(format!("=== content ===\n{}", msg.text));
        }
        room.selection.source = Some(dialogs::SourceDialog {
            title: format!("消息源码 · {}", msg.author),
            body: sections.join("\n\n"),
            opening: true,
        });
    }
}

pub fn send_rps(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, choice: u8) {
    let choice = choice.clamp(1, 3);
    if chat.bridge.is_some() {
        let remote_id = chat.rooms[index].remote_id;
        let account_uid = chat.account_uid(chat.rooms[index].account);
        if chat.send_command(
            account_uid,
            IcaCommand::SendRawMessage {
                room_id: remote_id,
                content: json!([{"type": "rps", "data": {"id": choice}}]),
            },
        ) {
            ui.toast("已发送猜拳");
        } else {
            ui.toast("猜拳发送失败").warning();
        }
    } else {
        let label = match choice {
            1 => "布",
            2 => "剪刀",
            _ => "石头",
        };
        chat.send_at(
            index,
            Message {
                text: format!("[猜拳: {label}]"),
                raw_msg: Some(json!([{"type": "rps", "data": {"id": choice}}])),
                ..Default::default()
            },
        );
    }
}

pub fn send_dice(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, value: u8) {
    let value = value.clamp(1, 6);
    if chat.bridge.is_some() {
        let remote_id = chat.rooms[index].remote_id;
        let account_uid = chat.account_uid(chat.rooms[index].account);
        if chat.send_command(
            account_uid,
            IcaCommand::SendRawMessage {
                room_id: remote_id,
                content: json!([{"type": "dice", "data": {"id": value}}]),
            },
        ) {
            ui.toast("已掷骰子");
        } else {
            ui.toast("骰子发送失败").warning();
        }
    } else {
        chat.send_at(
            index,
            Message {
                text: format!("[骰子: {value}]"),
                raw_msg: Some(json!([{"type": "dice", "data": {"id": value}}])),
                ..Default::default()
            },
        );
    }
}

pub fn send_shake(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    if chat.bridge.is_some() {
        let remote_id = chat.rooms[index].remote_id;
        let account_uid = chat.account_uid(chat.rooms[index].account);
        if chat.send_command(
            account_uid,
            IcaCommand::SendRawMessage {
                room_id: remote_id,
                content: json!([{"type": "shake"}]),
            },
        ) {
            chat.desktop.trigger_shake();
            ui.toast("已发送窗口抖动");
        } else {
            ui.toast("窗口抖动发送失败").warning();
        }
    } else {
        chat.send_at(
            index,
            Message {
                text: "[窗口抖动]".into(),
                raw_msg: Some(json!([{"type": "shake"}])),
                ..Default::default()
            },
        );
        chat.desktop.trigger_shake();
        ui.toast("窗口抖动");
    }
}

pub fn send_poke(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, target_id: i64, name: &str) {
    if target_id <= 1 {
        return;
    }
    if chat.bridge.is_none() {
        ui.toast(format!("已戳一戳 {name}（演示）"));
        return;
    }
    let room = &chat.rooms[index];
    let ok = if room.group {
        chat.dispatch(index, |room_id| IcaCommand::SendGroupPoke {
            room_id,
            target_id,
        })
        .is_ok()
    } else {
        let uid = chat.account_uid(room.account);
        chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "sendPoke".into(),
                args: vec![json!(target_id), json!(target_id)],
                expect_ack: false,
            },
        )
    };
    if ok {
        ui.toast(format!("已戳一戳 {name}"));
    } else {
        ui.toast("戳一戳发送失败").warning();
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
            if chat.bridge.is_none() {
                if let Some(m) = chat.rooms[index]
                    .messages
                    .iter_mut()
                    .find(|m| m.id == local_id)
                {
                    m.text = "消息已撤回".into();
                    m.system = true;
                    m.images.clear();
                    m.downloads.clear();
                    m.forward = None;
                    m.file = None;
                }
                chat.rooms[index].lookup.invalidate();
            } else if !remote_id.is_empty() {
                let remote_room = chat.rooms[index].remote_id;
                let account_uid = chat.account_uid(chat.rooms[index].account);
                chat.send_command(
                    account_uid,
                    IcaCommand::DeleteMessage(DeleteMessage::new(remote_room, remote_id)),
                );
            }
        }
    }
}

/// 多选时替换输入框，防止复制或取消操作意外发送草稿；同时驱动弹窗与延时撤回提示。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    let Some(index) = windows::index(chat, ui.window()) else {
        return false;
    };
    if ui.shortcut_pressed(Shortcut::command('j').shift()) {
        open_raw_card(chat, index);
    }
    tick(chat);
    dialogs::show_all(ui, chat, index);

    if !chat.rooms[index].selection.delayed.is_empty() {
        let now = Instant::now();
        let next = chat.rooms[index]
            .selection
            .delayed
            .iter()
            .map(|d| d.deadline.saturating_duration_since(now))
            .min()
            .unwrap_or(Duration::from_millis(250));
        ui.request_repaint_after(next.min(Duration::from_millis(250)));
        let mut cancel_local = None;
        let bg = ui.theme().muted;
        ui.row()
            .w_fill()
            .px(16)
            .py(4)
            .gap(8)
            .bg(bg)
            .items_center()
            .children(|ui| {
                for d in &chat.rooms[index].selection.delayed {
                    let secs = d.deadline.saturating_duration_since(now).as_secs().max(1);
                    ui.text(format!("延时撤回 ({secs}s): {}", d.preview))
                        .text_sm()
                        .muted();
                    if ui.button("取消").ghost().small().clicked() {
                        cancel_local = Some(d.local_id);
                    }
                }
            });
        if let Some(id) = cancel_local {
            chat.rooms[index]
                .selection
                .delayed
                .retain(|d| d.local_id != id);
        }
    }

    let room = &mut chat.rooms[index];
    if !room.selection.active() {
        return false;
    }

    let mut action = None;
    let surface = ui.theme().surface;
    let selected_count = room.selection.ids.len();
    let has_images = room
        .messages
        .iter()
        .any(|m| room.selection.selected(m.id) && m.images.iter().any(|p| p.bytes.is_some()));

    ui.key(("selection", room.id), |ui| {
        ui.row()
            .w_fill()
            .h(60)
            .px(12)
            .gap(6)
            .bg(surface)
            .items_center()
            .children(|ui| {
                ui.text(format!("已选 {selected_count} 条"))
                    .font_medium()
                    .w_fill()
                    .truncate();
                if ui
                    .button("复制所选")
                    .icon(IconName::Copy)
                    .primary()
                    .small()
                    .clicked()
                {
                    let text = room.selection.transcript(&room.messages);
                    if text.is_empty() {
                        ui.toast("所选消息已不可用").warning();
                    } else {
                        ui.copy_text(text);
                        ui.toast("已复制所选消息");
                    }
                    room.selection.ids.clear();
                }
                let fwd = ui.button("转发").outline().small().response();
                ui.dropdown_menu(&fwd).children(|ui| {
                    if ui.menu_item("逐条转发").icon(IconName::Share).clicked() {
                        action = Some(0);
                    }
                    if ui.menu_item("合并转发").icon(IconName::Files).clicked() {
                        action = Some(1);
                    }
                });
                let batch = ui
                    .button("更多")
                    .outline()
                    .small()
                    .icon(IconName::More)
                    .icon_only()
                    .tooltip("批量操作")
                    .response();
                ui.dropdown_menu(&batch).children(|ui| {
                    if has_images && ui.menu_item("批量保存图片").icon(IconName::Save).clicked()
                    {
                        action = Some(2);
                    }
                    if ui.menu_item("批量撤回").icon(IconName::Undo).clicked() {
                        action = Some(3);
                    }
                    if ui
                        .menu_item("批量删除")
                        .icon(IconName::Trash)
                        .danger()
                        .clicked()
                    {
                        action = Some(4);
                    }
                });
                if ui.button("取消多选").ghost().small().clicked() {
                    room.selection.ids.clear();
                }
            });
    });

    match action {
        Some(0) => {
            let ids = ordered_selected(&chat.rooms[index]);
            open_forward(chat, index, ids, false);
        }
        Some(1) => {
            let ids = ordered_selected(&chat.rooms[index]);
            open_forward(chat, index, ids, true);
        }
        Some(2) => {
            let rid = chat.rooms[index].id;
            chat.rooms[index].selection.save_batch_pending = true;
            ui.show_file_dialog(
                ("msg-ops-save-batch", rid),
                FileDialog::open_folder().title("选择批量保存图片的目录"),
            );
        }
        Some(3) => {
            chat.rooms[index].selection.dialog = Some(dialogs::ConfirmDialog {
                local: 0,
                kind: dialogs::ConfirmKind::RecallBatch,
                opening: true,
            });
        }
        Some(4) => {
            chat.rooms[index].selection.dialog = Some(dialogs::ConfirmDialog {
                local: 0,
                kind: dialogs::ConfirmKind::DeleteBatch,
                opening: true,
            });
        }
        _ => {}
    }

    if !chat.rooms[index].selection.active() {
        ui.request_repaint();
    }
    true
}

fn ordered_selected(room: &Room) -> Vec<u64> {
    room.messages
        .iter()
        .filter(|m| !m.system && !m.hidden && room.selection.selected(m.id))
        .map(|m| m.id)
        .collect()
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
    events::disconnect(chat, account);
}
