//! 发言人候选和昵称匹配：只有能唯一确定发言人时才向 Bridge 提交账号。

use std::collections::HashSet;

use crate::model::{Chat, Room};

#[derive(Default)]
pub struct SenderFilter {
    pub query: String,
    pub selected_id: Option<i64>,
    pub selected_name: String,
    pub scope: SenderScope,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SenderScope {
    #[default]
    CurrentRoom,
    AllRooms,
}

/// 从当前会话已加载消息收集发言人快捷候选项 `(sender_id, author)`。
pub fn known_senders(room: &Room) -> Vec<(i64, String)> {
    let mut seen_id = HashSet::new();
    let mut seen_name = HashSet::new();
    let mut list = Vec::new();
    for m in room.messages.iter().rev() {
        if m.system || m.hidden || m.author.trim().is_empty() {
            continue;
        }
        let ok = if m.sender_id > 0 {
            seen_id.insert(m.sender_id)
        } else {
            seen_name.insert(m.author.clone())
        };
        if ok {
            list.push((m.sender_id, m.author.clone()));
            if list.len() >= 12 {
                break;
            }
        }
    }
    list
}

pub fn resolve_sender_id(
    chat: &Chat,
    host_account: usize,
    form: &SenderFilter,
) -> (Option<i64>, String) {
    let raw = form.query.trim();
    if let Ok(id) = raw.parse::<i64>()
        && id > 0
    {
        return (Some(id), form.selected_name.trim().to_lowercase());
    }
    if let Some(id) = form.selected_id
        && id > 0
        && (raw.is_empty()
            || raw == id.to_string()
            || raw.eq_ignore_ascii_case(form.selected_name.trim()))
    {
        return (Some(id), form.selected_name.trim().to_lowercase());
    }
    let needle = raw.to_lowercase();
    if needle.is_empty() {
        return (None, String::new());
    }
    let mut matched_ids = HashSet::new();
    for room in &chat.rooms {
        if room.account != host_account && !chat.is_demo() {
            continue;
        }
        for m in &room.messages {
            if !m.system
                && !m.hidden
                && m.sender_id > 0
                && m.author.to_lowercase().contains(&needle)
            {
                matched_ids.insert(m.sender_id);
            }
        }
    }
    let resolved = (matched_ids.len() == 1).then(|| *matched_ids.iter().next().unwrap());
    (resolved, needle)
}
