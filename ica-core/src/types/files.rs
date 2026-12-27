//! 消息附带的文件类型。
//!
//! 覆盖图片、语音与普通文件；字段与 Bridge 的 `MessageFile` 一致，
//! `type` 在 Rust 里是关键字，因此线上字段名经 `rename` 映射。

use serde::{Deserialize, Serialize};

/// 一条消息附件（图片、语音或普通文件）的统一描述。`file_type` 是协议必填类型，其余元数据容错：
/// 历史缺 URL、字符串形式的大小、数字文本 ID 或异常可选尺寸只降级对应字段，不丢弃整条消息。
/// `asface` 与 `sub_type` 是从旧字段/别名提取的只读判定辅助，不会再序列化回协议。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageFile {
    /// 文件类型，对应线上的 `type` 字段。
    #[serde(rename = "type")]
    pub file_type: String,
    /// 文件地址；历史文件消息在 URL 尚未解析出来时会省略该字段。
    #[serde(default, deserialize_with = "url")]
    pub url: String,
    /// 视频或媒体附件提供的封面缩略图地址；没有时保持 None。
    #[serde(
        default,
        alias = "thumb",
        alias = "thumbUrl",
        alias = "thumbnail",
        alias = "thumbnailUrl",
        alias = "cover",
        deserialize_with = "text",
        skip_serializing
    )]
    pub thumbnail: Option<String>,
    /// 文件大小（字节），缺失时为 None。
    #[serde(default, deserialize_with = "size")]
    pub size: Option<i64>,
    /// 文件名。
    #[serde(default, deserialize_with = "text")]
    pub name: Option<String>,
    /// 文件 ID，部分操作（如下载、转发）需要它。
    #[serde(default, deserialize_with = "text")]
    pub fid: Option<String>,
    /// 在正文中的 UTF-16 偏移。错误的可选元数据不能导致整张图丢失。
    #[serde(
        default,
        deserialize_with = "number",
        skip_serializing_if = "Option::is_none"
    )]
    pub order: Option<u32>,
    #[serde(
        rename = "isFace",
        default,
        deserialize_with = "face",
        skip_serializing_if = "Option::is_none"
    )]
    pub is_face: Option<bool>,
    #[serde(
        default,
        deserialize_with = "number",
        skip_serializing_if = "Option::is_none"
    )]
    pub width: Option<u32>,
    #[serde(
        default,
        deserialize_with = "number",
        skip_serializing_if = "Option::is_none"
    )]
    pub height: Option<u32>,
    #[serde(default, deserialize_with = "face", skip_serializing)]
    pub asface: Option<bool>,
    #[serde(
        default,
        alias = "subType",
        deserialize_with = "sticker",
        skip_serializing
    )]
    pub sub_type: bool,
}

fn url<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_str()
        .unwrap_or_default()
        .to_owned())
}
fn text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(match value {
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}
fn size<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value.as_i64().or_else(|| value.as_str()?.parse().ok()))
}

fn number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Ok(serde_json::Value::deserialize(d)?
        .as_u64()
        .and_then(|n| n.try_into().ok()))
}

fn marked(value: &serde_json::Value, flag: &str) -> bool {
    value.as_u64() == Some(1)
        || value.as_str().is_some_and(|s| {
            let s = s.trim();
            s == "1" || s.eq_ignore_ascii_case(flag)
        })
}

fn face<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok((!value.is_null()).then(|| value == true || marked(&value, "true")))
}

fn sticker<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(marked(&serde_json::Value::deserialize(d)?, "sticker"))
}

impl MessageFile {
    /// 仅按协议 `type` 判断是否图片：等于 `image` 或以 `image/` 开头（忽略 ASCII 大小写）。
    /// 不看 URL、文件扩展名或 `sub_type`，因此表情子类型和普通图片都属于图片附件。
    pub fn is_image(&self) -> bool {
        self.file_type.eq_ignore_ascii_case("image")
            || self
                .file_type
                .get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))
    }
    /// 完整消息和局部补丁都接受 files 数组或旧版 file；同一附件不重复入列。
    pub fn decode_list(fields: &serde_json::Map<String, serde_json::Value>) -> Vec<Self> {
        let mut files = match fields.get("files") {
            Some(serde_json::Value::Array(items)) => items
                .iter()
                .filter_map(|v| Self::deserialize(v).ok())
                .collect(),
            Some(item) => Self::deserialize(item).ok().into_iter().collect(),
            None => Vec::new(),
        };
        if files.is_empty()
            && let Some(file) = fields.get("file").and_then(|v| Self::deserialize(v).ok())
        {
            files.push(file);
        }
        files
    }

    /// 文件名引用；未提供时为 None。
    pub fn get_name(&self) -> Option<&String> {
        self.name.as_ref()
    }
    /// 文件 ID 引用；未提供时为 None。
    pub fn get_fid(&self) -> Option<&String> {
        self.fid.as_ref()
    }
}
