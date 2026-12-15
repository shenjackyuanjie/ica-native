//! Bridge `renewMessage` 是 Partial<Message> 补丁（也可能是完整消息）；这里统一解析一次，
//! 供界面合并、检索索引与本地镜像共用，避免把它误当成必填齐全的完整协议消息。

use serde_json::{Map, Value};

use crate::ica::types::files::MessageFile;
use crate::ica::types::message::{RecallInfo, ReplyMessage, parse_recall_info};

#[derive(Clone, Debug)]
pub struct MessagePatch {
    /// 补丁原始字段，保留 null 与缺失的区别。
    pub fields: Map<String, Value>,
    pub content: Option<String>,
    /// `files` 出现时解析出的附件（null/空数组表示清空）。
    pub files: Option<Vec<MessageFile>>,
    /// `replyMessage` 是否在补丁中出现；出现且为 null 表示清除引用。
    pub reply_present: bool,
    pub reply: Option<ReplyMessage>,
    pub recall_info: Option<RecallInfo>,
    pub deleted: Option<bool>,
    pub reveal: Option<bool>,
    pub hide: Option<bool>,
    pub flash: Option<bool>,
}

impl MessagePatch {
    pub fn parse(update: &Value) -> Option<Self> {
        let fields = update.as_object()?.clone();
        let content = fields
            .get("content")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let files = fields.get("files").map(parse_files);
        let reply_present = fields.contains_key("replyMessage");
        let reply = fields.get("replyMessage").and_then(|value| {
            (!value.is_null())
                .then(|| serde_json::from_value::<ReplyMessage>(value.clone()).ok())
                .flatten()
        });
        let recall_value = fields
            .get("recallInfo")
            .or_else(|| fields.get("recall_info"));
        let recall_info = parse_recall_info(recall_value);
        let flag = |key: &str| fields.get(key).and_then(Value::as_bool);
        Some(Self {
            content,
            files,
            reply_present,
            reply,
            recall_info,
            deleted: flag("deleted"),
            reveal: flag("reveal"),
            hide: flag("hide"),
            flash: flag("flash"),
            fields,
        })
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.fields.get(key)
    }

    pub fn contains(&self, key: &str) -> bool {
        self.fields.contains_key(key)
    }

    /// 与消息脱敏共用的可见性判定：闪照优先，其次隐藏/撤回且未显式 reveal。
    pub fn redaction_reason(&self) -> Option<&'static str> {
        if self.flash == Some(true) {
            Some("闪照不支持查看")
        } else if self.deleted == Some(true) && self.reveal != Some(true) {
            Some("消息已撤回")
        } else if self.hide == Some(true) && self.reveal != Some(true) {
            Some("消息已隐藏")
        } else {
            None
        }
    }

    /// 墓碑保存的撤回信息文本：字符串原样保存，对象序列化为 JSON 字符串。
    pub fn recall_text(&self) -> Option<String> {
        let value = self
            .fields
            .get("recallInfo")
            .or_else(|| self.fields.get("recall_info"))?;
        match value {
            Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
            Value::Object(_) => Some(value.to_string()),
            _ => None,
        }
    }
}

/// 一条已解析的 `renewMessage` 事件：外层定位信息 + 补丁体。
#[derive(Clone, Debug)]
pub struct RenewalPatch {
    pub room_id: Option<i64>,
    pub message_id: String,
    pub patch: MessagePatch,
}

/// 已通过账号身份/连接门禁、可直接分发给各子系统的补丁事件。
#[derive(Clone, Debug)]
pub struct Renewal {
    pub account: usize,
    pub uin: i64,
    pub room_id: Option<i64>,
    pub message_id: String,
    pub patch: MessagePatch,
}

impl RenewalPatch {
    /// 从事件原始 payload（Socket.IO 参数数组或对象）解析。
    pub fn from_payload(payload: &Value) -> Option<Self> {
        let data = payload.get(0).unwrap_or(payload);
        let object = data.as_object()?;
        let message_id = match object.get("messageId")? {
            Value::String(id) if !id.is_empty() => id.clone(),
            Value::Number(id) => id.to_string(),
            _ => return None,
        };
        let room_id = object.get("roomId").and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_str()?.trim().parse::<i64>().ok())
        });
        let patch = MessagePatch::parse(object.get("message")?)?;
        Some(Self {
            room_id,
            message_id,
            patch,
        })
    }
}

fn parse_files(value: &Value) -> Vec<MessageFile> {
    let values: Vec<Value> = match value {
        Value::Array(items) => items.clone(),
        Value::Object(_) => vec![value.clone()],
        _ => Vec::new(),
    };
    values
        .into_iter()
        .filter_map(|item| serde_json::from_value::<MessageFile>(item).ok())
        .collect()
}
