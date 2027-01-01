//! 消息的协议类型。
//!
//! `Message` 是界面渲染用的归一化形态，由 Bridge 的原始 JSON 二次解析而来：
//! 必填字段缺失即报错，可选字段一律有默认值。发送侧另有 `SendMessage`、
//! `NewMessage`、`DeleteMessage` 等请求类型。

#[cfg(test)]
#[path = "tests/message.rs"]
mod tests;

use crate::types::{MessageId, RoomId, UserId, files::MessageFile};
use chrono::DateTime;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{self, Visitor},
};
use serde_json::{Value as JsonValue, json};
use std::fmt;

/// SQLite Bridge 原样下发 0/1；绝不能把缺失的 reveal 当成显式 false。
pub fn protocol_bool(value: &JsonValue) -> Option<bool> {
    value.as_bool().or_else(|| match value.as_i64()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    })
}

/// 归一 Bridge 可能以字符串或数字给出的消息 ID；空字符串、空值和非标量不算有效 ID。
///
/// 数字按 `serde_json` 已解析的值转成文本，不再强制转换成整数。
/// 引用解析与事件定位共用这一规则，不能把空 ID 当成可操作的墓碑键。
pub fn message_id(value: &JsonValue) -> Option<String> {
    match value {
        JsonValue::String(s) if !s.is_empty() => Some(s.clone()),
        JsonValue::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn reply_id<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    message_id(&JsonValue::deserialize(d)?).ok_or_else(|| de::Error::custom("无效的引用 ID"))
}

fn reply_file<'de, D: Deserializer<'de>>(d: D) -> Result<Option<MessageFile>, D::Error> {
    Ok(MessageFile::deserialize(JsonValue::deserialize(d)?).ok())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum At {
    /// @全体成员。
    All,
    /// 是否 @ 到当前用户。
    Bool(bool),
    /// 占位值
    #[default]
    None,
}

impl Serialize for At {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            At::All => serializer.serialize_str("all"),
            At::Bool(b) => serializer.serialize_bool(*b),
            At::None => serializer.serialize_none(),
        }
    }
}

impl<'de> Deserialize<'de> for At {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct AtVisitor;

        impl<'de> Visitor<'de> for AtVisitor {
            type Value = At;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a boolean or string")
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(At::Bool(value))
            }

            fn visit_str<E>(self, _value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(At::All)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(At::None)
            }

            fn visit_none<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(At::None)
            }
        }

        deserializer.deserialize_any(AtVisitor)
    }
}

/*export default interface LastMessage {
    content?: string
    timestamp?: string
    username?: string
    userId?: number
}
 */
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LastMessage {
    /// 摘要内容。
    pub content: Option<String>,
    /// 时间文本。
    pub timestamp: Option<String>,
    /// 发送者名字。
    pub username: Option<String>,
    /// 发送者 ID。
    #[serde(rename = "userId")]
    pub user_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplyMessage {
    /// 被回复的消息 ID。
    #[serde(rename = "_id", deserialize_with = "reply_id")]
    pub msg_id: String,
    /// 被回复消息的内容。
    pub content: String,
    /// 被回复消息带的单个文件。
    #[serde(
        default,
        deserialize_with = "reply_file",
        skip_serializing_if = "Option::is_none"
    )]
    pub file: Option<MessageFile>,
    /// 被回复消息带的文件列表。
    #[serde(default, deserialize_with = "deserialize_message_files")]
    pub files: Vec<MessageFile>,
    /// 被回复消息的发送者名字。
    #[serde(rename = "username")]
    pub sender_name: String,
}

/// 兼容 `files` 为单对象、数组或缺失三种形态。
fn deserialize_message_files<'de, D>(deserializer: D) -> Result<Vec<MessageFile>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = JsonValue::deserialize(deserializer)?;
    let values = match value {
        JsonValue::Array(values) => values,
        JsonValue::Null => return Ok(Vec::new()),
        value => vec![value],
    };
    Ok(values
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    /// 被 @ 的成员 ID；1 表示全体成员。
    pub user_id: i64,
    /// @ 的展示文本。
    pub text: String,
}

impl Mention {
    /// 转成发送协议里的提及对象：全体成员 ID 1 必须编码为字符串 `all`，其余成员使用数字 ID。
    pub fn as_value(&self) -> JsonValue {
        json!({
            "id": if self.user_id == 1 {
                json!("all")
            } else {
                json!(self.user_id)
            },
            "text": self.text,
        })
    }
}

/*
export default interface Message {
    _id: string | number
    senderId?: number
    username: string
    content: string
    code?: string
    timestamp?: string
    date?: string
    role?: string
    file?: MessageFile
    files: MessageFile[]
    time?: number
    replyMessage?: Message
    at?: boolean | 'all'
    deleted?: boolean
    system?: boolean
    mirai?: MessageMirai
    reveal?: boolean
    flash?: boolean
    title?: string
    anonymousId?: number
    anonymousflag?: string
    hide?: boolean
    bubble_id?: number
    subid?: number
    head_img?: string
}*/
/// 撤回事件附带的时间与操作者（`recallInfo` 可能是 JSON 字符串或对象）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecallInfo {
    /// 撤回时间（毫秒时间戳）。
    pub time: Option<i64>,
    /// 操作者展示文本，可能已由 Bridge 格式化为 `群名片(QQ号)`。
    pub operator: String,
}

/// 解析撤回附加信息，兼容 JSON 字符串与已展开对象、下划线式与驼峰式操作者字段。
///
/// 时间接受整数或十进制字符串；操作者 ID 接受非空文本或数字并转成文本。
/// 空白、缺失或类型不符的字段不会伪造数据；时间和操作者都取不到时返回 `None`。
pub fn parse_recall_info(value: Option<&JsonValue>) -> Option<RecallInfo> {
    let value = value?;
    let parsed;
    let object = match value {
        JsonValue::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                return None;
            }
            parsed = serde_json::from_str::<JsonValue>(text).ok()?;
            &parsed
        }
        JsonValue::Object(_) => value,
        _ => return None,
    };
    let time = object.get("time").and_then(|value| {
        value
            .as_i64()
            .or_else(|| value.as_str()?.trim().parse::<i64>().ok())
    });
    let operator = object
        .get("operator_id")
        .or_else(|| object.get("operatorId"))
        .and_then(|value| match value {
            JsonValue::String(text) => Some(text.trim().to_owned()),
            JsonValue::Number(number) => Some(number.to_string()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .unwrap_or_default();
    (time.is_some() || !operator.is_empty()).then_some(RecallInfo { time, operator })
}

/// {"message": {"_id":"idddddd","anonymousId":null,"anonymousflag":null,"bubble_id":0,"content":"test","date":"2024/02/18","files":[],"role":"admin","senderId":123456,"subid":1,"time":1708267062000_i64,"timestamp":"22:37:42","title":"索引管理员","username":"shenjack"},"roomId":-123456}
#[derive(Debug, Clone)]
pub struct Message {
    // /// 房间 id
    // pub room_id: RoomId,
    /// 消息 id
    pub msg_id: MessageId,
    /// 发送者 id
    pub sender_id: UserId,
    /// 发送者名字
    pub sender_name: String,
    /// 消息内容
    pub content: String,
    /// xml / json 内容
    pub code: JsonValue,
    /// 消息时间
    pub time: DateTime<chrono::Utc>,
    /// 渲染用时间文本，避免每帧重复格式化。
    pub time_text: String,
    /// 渲染用本地日期文本，用于相邻消息跨日期时显示日期分隔框。
    pub date_text: String,
    /// 身份
    pub role: String,
    /// 文件
    pub files: Vec<MessageFile>,
    /// 回复的消息
    pub reply: Option<ReplyMessage>,
    /// At
    pub at: At,
    /// 是否已撤回
    pub deleted: bool,
    /// 撤回时间与操作者（来自 recallInfo）。
    pub recall_info: Option<RecallInfo>,
    /// 是否是系统消息
    pub system: bool,
    /// Mirai 扩展数据
    pub mirai: JsonValue,
    /// 是否已主动显示
    pub reveal: bool,
    /// 是否为闪照
    pub flash: bool,
    /// "群主授予的头衔"
    pub title: String,
    /// 匿名消息 ID
    pub anonymous_id: Option<i64>,
    /// 是否已被隐藏
    pub hide: bool,
    /// 气泡 id
    pub bubble_id: i64,
    /// 子? id
    pub subid: i64,
    /// 头像 img?
    pub head_img: JsonValue,
    /// 原始消息 (准确来说是 json["message"])
    pub raw_msg: Option<Box<JsonValue>>,
    /// 收到的原始协议消息对象（整条，含未建模字段），供 renewMessage 等需要回传客户端消息的命令使用。
    pub wire: Option<Box<JsonValue>>,
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // 先反序列化为 serde_json::Value，然后从中二次解析成我们需要的类型
        let json = JsonValue::deserialize(deserializer)?;

        // 消息 id，必须存在
        let msg_id = json
            .get("_id")
            .and_then(message_id)
            .ok_or_else(|| de::Error::custom("缺少或无效的 _id"))?;
        // 发送者 id (Optional)
        let sender_id = json.get("senderId").and_then(|v| v.as_i64()).unwrap_or(-1);

        // 发送者名字 必有
        let sender_name = json
            .get("username")
            .and_then(|v| v.as_str())
            .ok_or_else(|| de::Error::custom("缺少或无效的 username"))?
            .to_string();

        // 消息内容
        let content = json
            .get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| de::Error::custom("缺少或无效的 content"))?
            .to_string();

        // xml / json 内容
        let code = json.get("code").cloned().unwrap_or(JsonValue::Null);

        // 消息时间 (优先使用 time 字段，没有则使用当前时间)
        let current = chrono::Utc::now();
        let time = json
            .get("time")
            .and_then(|v| v.as_i64())
            .and_then(parse_bridge_timestamp)
            .unwrap_or(current);
        // 消息时间在模型中统一保存为 UTC，显示时转换到系统本地时区。
        let local_time = time.with_timezone(&chrono::Local);
        let time_text = local_time.format("%H:%M:%S").to_string();
        let date_text = local_time.format("%Y/%m/%d").to_string();

        // 身份
        let role = json
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("未知")
            .to_string();

        // 文件列表
        let files = json
            .as_object()
            .map(MessageFile::decode_list)
            .unwrap_or_default();
        // 回复的消息
        let reply: Option<ReplyMessage> = match json.get("replyMessage") {
            Some(value) => {
                if !value.is_null() {
                    serde_json::from_value::<ReplyMessage>(value.clone()).ok()
                } else {
                    None
                }
            }
            None => None,
        };

        // At
        let at = serde_json::from_value::<At>(json.get("at").cloned().unwrap_or(JsonValue::Null))
            .unwrap_or(At::None);

        // 是否已撤回
        let deleted = json.get("deleted").and_then(protocol_bool).unwrap_or(false);
        let recall_info =
            parse_recall_info(json.get("recallInfo").or_else(|| json.get("recall_info")));
        // 是否是系统消息
        let system = json.get("system").and_then(protocol_bool).unwrap_or(false);
        // Mirai 扩展数据
        let mirai = json.get("mirai").cloned().unwrap_or(JsonValue::Null);
        // 是否已主动显示
        let reveal = json.get("reveal").and_then(protocol_bool).unwrap_or(false);
        // 是否为闪照
        let flash = json.get("flash").and_then(protocol_bool).unwrap_or(false);
        // "群主授予的头衔"
        let title = json
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        // 匿名消息 ID
        let anonymous_id = json.get("anonymousId").and_then(|v| v.as_i64());
        // 是否已被隐藏
        let hide = json.get("hide").and_then(protocol_bool).unwrap_or(false);
        // 气泡 id
        let bubble_id = json.get("bubble_id").and_then(|v| v.as_i64()).unwrap_or(1);
        // 子? id
        let subid = json.get("subid").and_then(|v| v.as_i64()).unwrap_or(1);
        // 头像 img?
        let head_img = json.get("head_img").cloned().unwrap_or(JsonValue::Null);
        // 原始消息 (有些场景 message 会出现在外层)
        let raw_msg = retain_raw_message_chain(&json);
        let wire = Some(Box::new(json));

        Ok(Self {
            msg_id,
            sender_id,
            sender_name,
            content,
            code,
            time,
            time_text,
            date_text,
            role,
            files,
            reply,
            at,
            deleted,
            recall_info,
            system,
            mirai,
            reveal,
            flash,
            title,
            anonymous_id,
            hide,
            bubble_id,
            subid,
            head_img,
            raw_msg,
            wire,
        })
    }
}

/// 按量级推断 Bridge 时间戳的单位（秒 / 毫秒 / 微秒）并转成 UTC。
fn parse_bridge_timestamp(value: i64) -> Option<DateTime<chrono::Utc>> {
    let magnitude = value.unsigned_abs();
    if magnitude >= 100_000_000_000_000 {
        DateTime::from_timestamp_micros(value)
    } else if magnitude >= 100_000_000_000 {
        DateTime::from_timestamp_millis(value)
    } else {
        DateTime::from_timestamp(value, 0)
    }
}

/// 保留原始消息链（数组或带 `type` 的对象），供特殊消息类型按原样处理。
fn retain_raw_message_chain(json: &JsonValue) -> Option<Box<JsonValue>> {
    let raw = json.get("message").unwrap_or(json);
    match raw {
        JsonValue::Array(values) if !values.is_empty() => Some(Box::new(raw.clone())),
        JsonValue::Object(map) if map.contains_key("type") => Some(Box::new(raw.clone())),
        _ => None,
    }
}

impl Message {
    /// 生成调试用的定宽文本行。
    pub fn output(&self) -> String {
        format!(
            // >10 >10 >15
            // >10 >15
            "{:>12}|{:<20}|{}",
            self.sender_id, self.sender_name, self.content
        )
    }

    /// 作为回复消息使用
    pub fn as_reply(&self) -> ReplyMessage {
        ReplyMessage {
            // 虽然其实只要这一条就行
            msg_id: self.msg_id.clone(),
            // 但是懒得动上面的了, 就这样吧
            content: self.content.clone(),
            file: self.files.last().cloned(),
            files: self.files.clone(),
            sender_name: self.sender_name.clone(),
        }
    }

    /// 获取回复
    pub fn get_reply(&self) -> Option<&ReplyMessage> {
        self.reply.as_ref()
    }

    /// 获取被回复消息的可变引用。
    pub fn get_reply_mut(&mut self) -> Option<&mut ReplyMessage> {
        self.reply.as_mut()
    }
}

/// 这才是 NewMessage
#[derive(Debug, Clone, Deserialize)]
pub struct NewMessage {
    #[serde(rename = "roomId")]
    pub room_id: RoomId,
    #[serde(rename = "message")]
    pub msg: Message,
}

impl NewMessage {
    /// 用房间与消息构造。
    pub fn new(room_id: RoomId, msg: Message) -> Self {
        Self { room_id, msg }
    }

    /// 创建一条对这条消息的回复
    pub fn reply_with(&self, content: &str) -> SendMessage {
        SendMessage::new(content.to_string(), self.room_id, Some(self.msg.as_reply()))
    }

    /// 作为被删除的消息
    pub fn as_deleted(&self) -> DeleteMessage {
        DeleteMessage {
            room_id: self.room_id,
            message_id: self.msg.msg_id.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileAttachment {
    /// 附件类型。
    #[serde(rename = "type")]
    pub file_type: String,
    /// 本地路径。
    pub path: String,
    /// 大小（字节）。
    pub size: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageAttachment {
    /// base64 数据（`data:` URL 形式）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b64: Option<String>,
    /// 图片地址。与 b64 同时存在时用作自发回显地址，上传仍使用 b64。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// MIME 类型。
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub file_type: Option<String>,
    /// 文件 ID。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fid: Option<String>,
    /// 图片插入正文的位置（UTF-16 偏移）；缺失时按附件顺序追加。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendMessage {
    /// 就是消息内容
    pub content: String,
    /// 发送的房间 id
    #[serde(rename = "roomId")]
    pub room_id: RoomId,
    /// 回复的消息
    #[serde(rename = "replyMessage")]
    pub reply_to: Option<ReplyMessage>,
    /// @ 谁
    #[serde(rename = "at")]
    pub at: JsonValue,
    /// 内嵌图片（base64 或 URL）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<ImageAttachment>,
    /// 文件附件（分块上传后使用）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<FileAttachment>,
    /// 是否当作表情发送
    ///
    /// 默认 false
    pub sticker: bool,
}

/// Bridge 的 `sendMessage` 入口限制整个 JSON 请求体，而不是解码前的原图。
pub const MAX_SEND_BODY_BYTES: usize = 100 << 20;
/// 仅用于提前停止构造不可能装下的图片；最终仍要计入每张图的填充和其余 JSON。
pub const MAX_IMAGE_PAYLOAD_BYTES: usize = MAX_SEND_BODY_BYTES / 4 * 3;
pub const SEND_BODY_TOO_LARGE: &str =
    "图文消息编码后超过 Bridge 的 100 MiB 上限，请减少图片、压缩或缩短正文后重试";

impl SendMessage {
    /// 构造一条纯文本待发送消息。
    pub fn new(content: String, room_id: RoomId, reply_to: Option<ReplyMessage>) -> Self {
        Self {
            content,
            room_id,
            reply_to,
            at: json!([]),
            media: Vec::new(),
            file: None,
            sticker: false,
        }
    }

    /// 入队前精确计算 HTTP JSON 长度，避免在界面线程编码、复制整批图片。
    ///
    /// 复用真实附件构造器生成空图，保留 MIME、data 前缀、固定长度的 CDN 地址和位置。
    /// 标准 Base64 字符不会被 JSON 转义，只需逐张补回含填充的编码长度。正文、引用、
    /// 提及和已有媒体仍按实际发送格式序列化，不能按字符数或原图总量估算。
    pub fn check_image_body(
        &self,
        images: &[(String, std::sync::Arc<[u8]>)],
        orders: Option<&[u32]>,
    ) -> Result<(), &'static str> {
        let mut envelope = self.clone();
        let mut remaining = MAX_SEND_BODY_BYTES;
        let orders = orders.filter(|orders| orders.len() == images.len());
        for (index, (mime, bytes)) in images.iter().enumerate() {
            let encoded = base64::encoded_len(bytes.len(), true).ok_or(SEND_BODY_TOO_LARGE)?;
            remaining = remaining.checked_sub(encoded).ok_or(SEND_BODY_TOO_LARGE)?;
            envelope.add_img(&[], mime);
            if let Some(orders) = orders {
                envelope.media[self.media.len() + index].order = Some(orders[index] as usize);
            }
        }
        let json = serde_json::to_vec(&envelope).map_err(|_| "图文消息编码失败")?;
        if json.len() > remaining {
            return Err(SEND_BODY_TOO_LARGE);
        }
        Ok(())
    }

    /// 序列化成 Bridge 接受的 JSON 值。
    pub fn as_value(&self) -> JsonValue {
        serde_json::to_value(self).unwrap()
    }

    /// 是否至少有一张图片带非空 base64 数据；仅 URL 的图片和普通文件附件不计入。
    /// 发送路由据此选择需要显式接收确认的 HTTP 通道，而不是按消息文本或扩展名猜测。
    pub fn has_base64_media(&self) -> bool {
        self.media.iter().any(|attachment| {
            attachment
                .b64
                .as_deref()
                .is_some_and(|value| !value.is_empty())
        })
    }

    /// 设置 @ 的成员列表。
    pub fn set_mentions(&mut self, mentions: &[Mention]) {
        self.at = JsonValue::Array(mentions.iter().map(Mention::as_value).collect());
    }

    /// 用一张新图整体替换待发送图片列表，并把表情发送标志设为 `as_sticker`。
    ///
    /// `file` 编码为带 `data:<MIME>;base64,` 前缀的单个内嵌附件；`file_type` 原样写入 MIME。
    /// 普通文件附件和正文不在修改范围内；追加而不清空请用 [`SendMessage::add_img`]。
    pub fn set_img(&mut self, file: &[u8], file_type: &str, as_sticker: bool) {
        self.sticker = as_sticker;
        self.media.clear();
        self.add_img(file, file_type);
    }

    /// 与 Electron 一致：上传仍用实际图片字节，另给旧 Bridge 私聊回显提供短地址。
    /// 否则旧版会把 `img.url || img.b64` 的整个 data URI 当作历史图片地址保存。
    pub fn add_img(&mut self, file: &[u8], file_type: &str) {
        use base64::{Engine as _, engine::general_purpose};
        use md5::{Digest, Md5};
        let mut b64 = format!("data:{file_type};base64,");
        general_purpose::STANDARD.encode_string(file, &mut b64);
        let url = file_type.starts_with("image/").then(|| {
            let hash = hex::encode_upper(Md5::digest(file));
            format!("https://gchat.qpic.cn/gchatpic_new/0/0-0-{hash}/0")
        });
        self.media.push(ImageAttachment {
            b64: Some(b64),
            url,
            file_type: Some(file_type.to_string()),
            fid: None,
            order: None,
        });
    }
}

/// 被删除的消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteMessage {
    /// 目标会话。
    pub room_id: RoomId,
    /// 被删除的消息 ID。
    pub message_id: MessageId,
}

impl DeleteMessage {
    /// 构造删除请求。
    pub fn new(room_id: RoomId, message_id: MessageId) -> Self {
        Self {
            room_id,
            message_id,
        }
    }

    /// 序列化成 Bridge 接受的 JSON 值。
    pub fn as_value(&self) -> JsonValue {
        serde_json::to_value(self).unwrap()
    }
}
