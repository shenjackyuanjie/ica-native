//! 转发、原始卡片与来源跳转。

use std::collections::HashSet;

use crate::chat::message_ops::dialogs;
use crate::model::Chat;

pub fn open_forward(chat: &mut Chat, index: usize, ids: Vec<u64>, merged: bool) {
    open_forward_with_mode(chat, index, ids, merged, false);
}

pub fn open_forward_anonymous(chat: &mut Chat, index: usize, ids: Vec<u64>) {
    open_forward_with_mode(chat, index, ids, true, true);
}

fn open_forward_with_mode(
    chat: &mut Chat,
    index: usize,
    ids: Vec<u64>,
    merged: bool,
    hide_sender: bool,
) {
    if let Some(room) = chat.rooms.get_mut(index)
        && !ids.is_empty()
    {
        let messages = room
            .messages
            .iter()
            .filter(|message| ids.contains(&message.id))
            .map(|message| (message.id, message.content_version))
            .collect();
        room.selection.forward = Some(dialogs::ForwardDialog {
            messages,
            merged,
            hide_sender,
            sort: dialogs::ForwardSort::Recent,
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
