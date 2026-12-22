//! Noticer 发送请求的错误体、目标解析与图片校验。
//!
//! 这里只做纯解析与校验，不接触网络或队列：令牌认证后的目标房间查找由调用方
//! 传入该账号自己的房间表，避免任何跨账号路由。严格模式字段白名单与旧版兼容
//! 约定保持：未知字段、混用的图片字段与不匹配的 MIME 都会被明确拒绝。

use crate::bridge::noticer::ApiError;
use crate::ica::{NoticerImage, NoticerSendPayload};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use base64::Engine;
use ica_config::noticer::{NoticerConfig, NoticerRoom};
use serde_json::{Map, Value as JsonValue};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

/// `Idempotency-Key` 请求头的最大长度（字符）。
pub const IDEMPOTENCY_KEY_MAX_LENGTH: usize = 128;
/// 支持的图片 MIME 白名单；按文件头探测出的真实类型必须落在该集合内。
pub const SUPPORTED_IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

/// 发送目标的响应标签：命名房间返回房间名，直发返回数字 room_id。
#[derive(Debug, Clone)]
pub enum TargetRoute {
    Named(String),
    Direct,
}

/// 一条发送请求解析后的目标：该账号下的具体房间。
#[derive(Debug, Clone)]
pub struct Target {
    /// 目标房间 ID（负数群聊，正数私聊）。
    pub room_id: i64,
    /// 命名房间或直发路由。
    pub route: TargetRoute,
}

impl Target {
    /// 成功响应中 `room` 字段的取值：命名房间用名字，直发用 `room_{id}` 兼容旧版。
    pub fn label(&self) -> String {
        match &self.route {
            TargetRoute::Named(name) => name.clone(),
            TargetRoute::Direct => format!("room_{}", self.room_id),
        }
    }
}

/// 请求体解析成功后的中间结果：目标、待发送载荷与附加元数据。
#[derive(Debug, Clone)]
pub struct ParsedSend {
    /// 解析出的发送目标。
    pub target: Target,
    /// 交给 Bridge 的发送载荷（房间、文本、图片、是否作表情）。
    pub payload: NoticerSendPayload,
    /// 图片字节总数，入队时计入该账号的图片字节预算。
    pub image_bytes: usize,
}

/// 两种严格端点语义，决定路由字段与成功响应字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendMode {
    /// `/v1/send` 与 `/v1/ask`：按该账号房间名路由，响应带 `room`。
    Named,
    /// `/v1/send/direct` 与 `/v1/ask/direct`：直接给 `room_id`，响应带 `room_id`。
    Direct,
}

impl SendMode {
    fn route_field(self) -> &'static str {
        match self {
            Self::Named => "room",
            Self::Direct => "room_id",
        }
    }
}

/// 发送类请求的公共字段白名单（含目标字段）。
fn allowed_fields(mode: SendMode, ask: bool) -> Vec<&'static str> {
    let mut fields = vec![
        mode.route_field(),
        "message",
        "image",
        "image_base64",
        "images",
        "image_type",
        "as_sticker",
    ];
    if ask {
        fields.extend(["responders", "timeout_seconds"]);
    }
    fields
}

/// 把已通过「必须是 JSON 对象」校验的请求体解析为 `ParsedSend`。
///
/// 未知字段按白名单拒绝；命名模式只在该账号的 `rooms` 中查找房间名，
/// 直发模式只接受整数 `room_id`；文本与图片至少提供一项。
pub fn build_send(
    config: &NoticerConfig,
    rooms: &BTreeMap<String, NoticerRoom>,
    value: &JsonValue,
    mode: SendMode,
    ask: bool,
) -> Result<ParsedSend, ApiError> {
    let object = value.as_object().expect("调用方已验证 JSON 对象");
    let allowed = allowed_fields(mode, ask);
    let unknown = object
        .keys()
        .filter(|key| !allowed.contains(&key.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "unknown_field",
            format!("unknown field(s): {}", unknown.join(", ")),
        ));
    }

    let target = match mode {
        SendMode::Direct => {
            let room_id = require_room_id(object.get("room_id"))?;
            Target {
                room_id,
                route: TargetRoute::Direct,
            }
        }
        SendMode::Named => {
            let room_name = object
                .get("room")
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|room| !room.is_empty())
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "room_required",
                        format!(
                            "`room` is required (available rooms: {})",
                            rooms.keys().cloned().collect::<Vec<_>>().join(", ")
                        ),
                    )
                })?;
            let room = rooms.get(room_name).ok_or_else(|| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "unknown_room",
                    format!(
                        "unknown room '{room_name}', available: {}",
                        rooms.keys().cloned().collect::<Vec<_>>().join(", ")
                    ),
                )
            })?;
            Target {
                room_id: room.room_id,
                route: TargetRoute::Named(room_name.to_string()),
            }
        }
    };

    let message = match object.get("message") {
        None | Some(JsonValue::Null) => String::new(),
        Some(JsonValue::String(message)) => message.clone(),
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_message",
                "`message` must be a string",
            ));
        }
    };
    let (images, as_sticker) = parse_images(config, object)?;
    if message.is_empty() && images.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "content_required",
            "`message`, `image`, or `images` is required",
        ));
    }
    let image_bytes = images.iter().map(|image| image.data.len()).sum();
    Ok(ParsedSend {
        payload: NoticerSendPayload {
            room_id: target.room_id,
            content: message,
            images,
            as_sticker,
        },
        target,
        image_bytes,
    })
}

/// 从 JSON 值中取 `room_id`，缺失或不是整数时返回 `invalid_room_id` 错误。
fn require_room_id(value: Option<&JsonValue>) -> Result<i64, ApiError> {
    value.and_then(JsonValue::as_i64).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_room_id",
            "`room_id` must be an integer",
        )
    })
}

/// 解析图片字段，返回 `(图片列表, 是否全部作表情发送)`。
///
/// 两种互斥写法：`images` 数组（每项过字段白名单）或单个
/// `image` / `image_base64` 字段；两者混用、`image` 与 `image_base64` 并用都会报错。
fn parse_images(
    config: &NoticerConfig,
    object: &Map<String, JsonValue>,
) -> Result<(Vec<NoticerImage>, bool), ApiError> {
    if let Some(images) = object.get("images") {
        let conflicts = ["image", "image_base64", "image_type", "as_sticker"]
            .into_iter()
            .filter(|field| object.contains_key(*field))
            .collect::<Vec<_>>();
        if !conflicts.is_empty() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "conflicting_image_fields",
                format!("`images` cannot be combined with: {}", conflicts.join(", ")),
            ));
        }
        let values = images.as_array().ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_images",
                "`images` must be an array",
            )
        })?;
        if values.is_empty() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_images",
                "`images` must contain at least one image",
            ));
        }
        if values.len() > config.max_image_count {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_images",
                format!("too many images (max {})", config.max_image_count),
            ));
        }
        let mut parsed = Vec::with_capacity(values.len());
        let mut total = 0;
        for (index, value) in values.iter().enumerate() {
            let image = parse_image_value(config, value, None, false).map_err(|error| {
                ApiError::new(
                    error.status,
                    error.code,
                    format!("images[{index}]: {}", error.message),
                )
            })?;
            total += image.data.len();
            if total > config.max_total_image_size_bytes {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_images",
                    format!(
                        "images total too large (max {} bytes)",
                        config.max_total_image_size_bytes
                    ),
                ));
            }
            parsed.push(image);
        }
        return Ok((parsed, false));
    }

    if object.contains_key("image") && object.contains_key("image_base64") {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_image",
            "`image` and `image_base64` cannot be combined",
        ));
    }
    let top_mime = object
        .get("image_type")
        .and_then(JsonValue::as_str)
        .unwrap_or("image/png");
    let top_sticker = match object.get("as_sticker") {
        None => false,
        Some(JsonValue::Bool(value)) => *value,
        Some(_) => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_image",
                "`as_sticker` must be a boolean",
            ));
        }
    };
    let value = object.get("image").or_else(|| object.get("image_base64"));
    let Some(value) = value else {
        return Ok((Vec::new(), false));
    };
    let mut image = parse_image_value(config, value, Some(top_mime), true)?;
    let object_sticker = value
        .as_object()
        .and_then(|value| value.get("as_sticker"))
        .and_then(JsonValue::as_bool);
    let as_sticker = object_sticker.unwrap_or(top_sticker);
    if as_sticker {
        image.mime = normalize_image_type(&image.mime)?;
    }
    Ok((vec![image], as_sticker))
}

/// 解析单个图片值：支持 data URL、裸 base64 字符串或对象三种形态。
///
/// 解析出的字节必须通过三道校验：非空、不超过单图上限、
/// 且按文件头探测出的真实类型与声明 MIME 一致（防止改扩展名浑水摸鱼）。
fn parse_image_value(
    config: &NoticerConfig,
    value: &JsonValue,
    fallback_mime: Option<&str>,
    allow_sticker: bool,
) -> Result<NoticerImage, ApiError> {
    let (base64_value, mime) = match value {
        JsonValue::String(value) => {
            let trimmed = value.trim();
            if trimmed
                .get(..5)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
            {
                let rest = &trimmed[5..];
                let marker = rest.to_ascii_lowercase().find(";base64,").ok_or_else(|| {
                    ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_image",
                        "invalid image data URL",
                    )
                })?;
                let mime = &rest[..marker];
                let data = &rest[marker + ";base64,".len()..];
                (data, mime)
            } else {
                (trimmed, fallback_mime.unwrap_or("image/png"))
            }
        }
        JsonValue::Object(object) => {
            let allowed: &[&str] = if allow_sticker {
                &["base64", "type", "as_sticker"]
            } else {
                &["base64", "type"]
            };
            let unknown = object
                .keys()
                .filter(|key| !allowed.contains(&key.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            if !unknown.is_empty() {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_image",
                    format!("unknown image field(s): {}", unknown.join(", ")),
                ));
            }
            let data = object
                .get("base64")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_image",
                        "image object requires string `base64`",
                    )
                })?;
            let mime = object
                .get("type")
                .and_then(JsonValue::as_str)
                .or(fallback_mime)
                .unwrap_or("image/png");
            (data, mime)
        }
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_image",
                "image must be a base64 string or object",
            ));
        }
    };
    let mime = normalize_image_type(mime)?;
    let compact_base64 = base64_value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>();
    let data = base64::engine::general_purpose::STANDARD
        .decode(compact_base64)
        .map_err(|_| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_image",
                "invalid image base64",
            )
        })?;
    if data.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_image",
            "image is empty",
        ));
    }
    if data.len() > config.max_image_size_bytes {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_image",
            format!(
                "image too large (max {} bytes)",
                config.max_image_size_bytes
            ),
        ));
    }
    let detected_mime = detect_image_type(&data).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_image",
            "unsupported or malformed image data",
        )
    })?;
    if detected_mime != mime {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_image",
            format!("image MIME mismatch: declared {mime}, detected {detected_mime}"),
        ));
    }
    Ok(NoticerImage {
        mime,
        data: Arc::from(data),
    })
}

/// 按文件头识别图片类型；无法识别时返回 `None`（调用方按不支持处理）。
fn detect_image_type(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// 规范化 MIME：去空白、转小写，把 `image/jpg` 归一为 `image/jpeg`，
/// 并确保落在 `SUPPORTED_IMAGE_TYPES` 白名单内。
fn normalize_image_type(mime: &str) -> Result<String, ApiError> {
    let mime = mime.trim().to_ascii_lowercase();
    let mime = if mime == "image/jpg" {
        "image/jpeg".to_string()
    } else {
        mime
    };
    if !SUPPORTED_IMAGE_TYPES.contains(&mime.as_str()) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_image",
            format!("unsupported image type: {mime}"),
        ));
    }
    Ok(mime)
}

/// 校验 `Idempotency-Key` 请求头：1..=128 字符、可打印 ASCII 且不含空白。
///
/// 未携带该头时返回 `Ok(None)`（不启用幂等）；格式错误返回可读的失败原因。
pub fn validate_idempotency_key(headers: &HeaderMap) -> Result<Option<String>, String> {
    let Some(value) = headers.get("idempotency-key") else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|_| "Idempotency-Key must use printable ASCII without spaces".to_string())?;
    if !(1..=IDEMPOTENCY_KEY_MAX_LENGTH).contains(&value.len()) {
        return Err(format!(
            "Idempotency-Key must contain 1 to {IDEMPOTENCY_KEY_MAX_LENGTH} characters"
        ));
    }
    if !value.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return Err("Idempotency-Key must use printable ASCII without spaces".to_string());
    }
    Ok(Some(value.to_string()))
}

/// 计算请求指纹（SHA-256）：路径、房间、文本、表情标志与每张图片。
///
/// 字段间用 `0` 字节分隔，避免拼接歧义；图片只参与摘要不落日志。
/// 同键但指纹不同视为冲突，拒绝复用。
pub fn send_fingerprint(path: &str, parsed: &ParsedSend) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(path.as_bytes());
    digest.update([0]);
    digest.update(parsed.target.room_id.to_string().as_bytes());
    digest.update([0]);
    digest.update(parsed.target.label().as_bytes());
    digest.update([0]);
    digest.update(parsed.payload.content.as_bytes());
    digest.update([0]);
    digest.update([u8::from(parsed.payload.as_sticker)]);
    for image in &parsed.payload.images {
        digest.update(image.mime.as_bytes());
        digest.update([0]);
        digest.update(&image.data);
    }
    digest.finalize().into()
}

/// 常量时间字节比较：先比长度，再按位累积差异，避免逐字节提前返回泄露信息。
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0_u8, |diff, (left, right)| diff | (left ^ right))
        == 0
}

/// 生成请求标识：纳秒时间戳 + 进程内自增计数，保证同一进程内不重复。
pub fn next_request_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{now:016x}{counter:016x}")
}

/// 统一构造 JSON 响应并附加额外头部（`extend` 保留已存在的同名字段）。
pub fn json_with_headers(
    status: StatusCode,
    value: JsonValue,
    headers: HeaderMap,
) -> axum::response::Response {
    let mut response = (status, axum::Json(value)).into_response();
    response.headers_mut().extend(headers);
    response
}
