//! 消息操作子弹窗的公共类型、表情表与入口汇总。

mod card;
mod confirm;
mod forward;
mod inspect;

use std::collections::HashSet;

use cpui::Ui;
use serde_json::{Value, json};

use crate::model::{Chat, Message};

#[cfg(test)]
pub use forward::ForwardOutcome;

const FORWARD_DIALOG: &str = "ica-msg-forward-picker";
const RAW_CARD_DIALOG: &str = "ica-msg-raw-card";
const SOURCE_DIALOG: &str = "ica-msg-source-view";
const REACTION_DIALOG: &str = "ica-msg-reaction-picker";
const CONFIRM_DIALOG: &str = "ica-msg-confirm";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConfirmKind {
    RecallSingle(u64),
    DeleteSingle(u64),
    RecallBatch,
    DeleteBatch,
}

pub struct ConfirmDialog {
    pub local: u64,
    pub kind: ConfirmKind,
    pub opening: bool,
}

pub struct ForwardDialog {
    pub ids: Vec<u64>,
    pub merged: bool,
    pub hide_sender: bool,
    pub query: String,
    pub targets: HashSet<i64>,
    pub opening: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RawCardKind {
    Json,
    Xml,
}

pub struct RawCardDialog {
    pub kind: RawCardKind,
    pub content: String,
    pub error: Option<&'static str>,
    pub opening: bool,
}

pub struct SourceDialog {
    pub title: String,
    pub body: String,
    pub opening: bool,
}

pub struct ReactionDialog {
    pub local_id: u64,
    pub opening: bool,
}

pub const QUICK_REACTIONS: &[(&str, u8, &str, &str)] = &[
    ("424", 1, "👍", "赞"),
    ("66", 1, "❤️", "爱心"),
    ("63", 1, "🌹", "玫瑰"),
    ("277", 1, "🐶", "汪"),
    ("319", 1, "🎉", "比心/庆祝"),
    ("317", 1, "💯", "100分"),
    ("76", 1, "👏", "赞同"),
    ("128077", 2, "👍", "大拇指"),
    ("10084", 2, "❤️", "红心"),
    ("128514", 2, "😂", "笑哭"),
    ("128293", 2, "🔥", "火"),
    ("127881", 2, "🎉", "礼花"),
];

pub fn reaction_label(id: &str, kind: u8) -> String {
    if let Some((_, _, emoji, _)) = QUICK_REACTIONS
        .iter()
        .find(|(eid, ekind, _, _)| *eid == id && *ekind == kind)
    {
        return (*emoji).to_owned();
    }
    if kind == 2
        && let Ok(code) = id.parse::<u32>()
        && let Some(ch) = char::from_u32(code)
    {
        return ch.to_string();
    }
    format!("[{id}]")
}

pub fn show_all(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    confirm::show(ui, chat, index);
    forward::show(ui, chat, index);
    card::show(ui, chat, index);
    inspect::show_source(ui, chat, index);
    inspect::show_reaction(ui, chat, index);
    crate::chat::message_ops::save::poll_single(ui, chat, index);
    crate::chat::message_ops::save::poll_batch(ui, chat, index);
}

pub fn build_forward_node(msg: &Message, hide_sender: bool) -> Value {
    let nickname = if hide_sender {
        "匿名成员"
    } else {
        msg.reply_author.as_deref().unwrap_or(&msg.author)
    };
    let user_id = if hide_sender || msg.sender_id <= 0 {
        10000
    } else {
        msg.sender_id
    };
    let message_elements = if let Some(raw) = &msg.raw_msg {
        match raw {
            Value::Array(items) if !items.is_empty() => Value::Array(items.clone()),
            Value::Object(map) if map.contains_key("type") => json!([raw]),
            _ => json!([{"type": "text", "data": {"text": msg.text}}]),
        }
    } else if !msg.text.is_empty() {
        json!([{"type": "text", "data": {"text": msg.text}}])
    } else {
        json!([{"type": "text", "data": {"text": msg.file.as_deref().unwrap_or("[消息]")}}])
    };
    json!({
        "user_id": user_id,
        "nickname": nickname,
        "message": message_elements,
        "time": msg.timestamp_ms / 1000,
        "id": msg.remote_id,
        "consistent": true,
    })
}
