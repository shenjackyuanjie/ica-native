//! 转发使用 Bridge 的 OneBot 形状消息链，不把来源会话的 @ 和引用发送到目标。

#[cfg(test)]
#[path = "tests/forward_payload.rs"]
mod tests;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::chat::history::{self, Part};
use crate::ica::types::files::MessageFile;
use crate::media::{Remote, roaming_preview_url};
use crate::model::{MAX_IMAGE_BYTES, Message, Picture};

const UNSUPPORTED: &str = "该文件不支持转发";
const UNAVAILABLE_IMAGE: &str = "[图片不可用]";
const MERGED_VOICE: &str = "[语音] 语音无法合并转发";
const ANONYMOUS_NAME: &str = "匿名成员";

pub fn build_forward_node(msg: &Message, hide_sender: bool) -> Value {
    let mut node = json!({
        "user_id": if hide_sender || msg.sender_id <= 0 { 10000 } else { msg.sender_id },
        "nickname": if hide_sender { ANONYMOUS_NAME } else { msg.reply_author.as_deref().unwrap_or(&msg.author) },
        "message": elements(msg, true),
        "time": msg.timestamp_ms / 1000,
        "consistent": !hide_sender,
    });
    // 匿名节点由合成内容构建，不能携带可反查原发言人的消息标识。
    if !hide_sender && !msg.remote_id.is_empty() {
        node["id"] = json!(msg.remote_id);
    }
    node
}

fn text(value: &str) -> Value {
    json!({"type":"text", "data":{"text":value}})
}

fn append_text(chain: &mut Vec<Value>, value: &str, msg: &Message) {
    for part in history::parse_with(value, &msg.mentions, false) {
        chain.push(match part {
            Part::Text(s) | Part::Link(s) => text(s),
            Part::At(_, name) => text(&name),
            Part::Face(id, _) => json!({"type":"face", "data":{"id":id}}),
        });
    }
}

fn inline_bytes(source: &str, mime_prefix: &str, limit: usize) -> Option<Vec<u8>> {
    let encoded = source.strip_prefix("base64://").or_else(|| {
        let (mime, encoded) = source.strip_prefix("data:")?.split_once(";base64,")?;
        mime.starts_with(mime_prefix).then_some(encoded)
    })?;
    if encoded.len() > limit.div_ceil(3) * 4 {
        return None;
    }
    let bytes = STANDARD.decode(encoded).ok()?;
    (1..=limit).contains(&bytes.len()).then_some(bytes)
}

fn media_element(kind: &str, file: &str) -> Value {
    if kind == "image" {
        json!({"type":"image", "data":{"file":file, "type":"image"}})
    } else {
        json!({"type":kind, "data":{"file":file}})
    }
}

fn image_bytes(bytes: &[u8]) -> Option<Value> {
    use image::ImageFormat::{Gif, Jpeg, Png, WebP};
    if bytes.len() > MAX_IMAGE_BYTES
        || !matches!(image::guess_format(bytes), Ok(Png | Jpeg | Gif | WebP))
    {
        return None;
    }
    Some(media_element(
        "image",
        &format!("base64://{}", STANDARD.encode(bytes)),
    ))
}

fn trusted_image_url(source: &str) -> Option<String> {
    // Remote 同时接收独立的公网图片路径，而 Bridge 不受本地公网 DNS/重定向策略保护。
    // 两个现有判定取交集，仅传已经规范化的 QQ 媒体 HTTPS 地址。
    if !source.starts_with("https://") {
        return None;
    }
    let remote = Remote::parse(source)?;
    roaming_preview_url(remote.source_url()).map(|url| url.to_string())
}

pub fn checked_image(sources: &[Option<&str>], pic: Option<&Picture>) -> Option<Value> {
    // 合并转发通过 Socket.IO 的 makeForward 发送；优先复用已核验的 QQ HTTPS
    // 地址，避免把整张图片展开成 base64 后撑大单次 Socket.IO 帧。只有没有
    // 可复用地址时才退回内嵌图片，且仍受单图 16 MiB 限制。
    sources
        .iter()
        .copied()
        .flatten()
        .chain(pic.and_then(|p| p.remote.as_ref()).map(Remote::source_url))
        .find_map(trusted_image_url)
        .map(|url| media_element("image", &url))
        .or_else(|| {
            pic.and_then(|p| p.bytes.as_deref())
                .and_then(image_bytes)
                .or_else(|| {
                    sources
                        .iter()
                        .flatten()
                        .find_map(|s| image_bytes(&inline_bytes(s, "image/", MAX_IMAGE_BYTES)?))
                })
        })
}

fn picture(sources: &[Option<&str>], pic: Option<&Picture>) -> Value {
    checked_image(sources, pic).unwrap_or_else(|| text(UNAVAILABLE_IMAGE))
}

pub fn checked_voice(sources: &[Option<&str>]) -> Option<Value> {
    const MAX_VOICE_BYTES: usize = 1024 * 1024;
    // 多个适配器将裸 file（包括名字看似缓存标识的值）解释为文件路径，而不是协议资源 ID。
    // 只发送不需要打开文件或访问网络的内嵌 SILK/AMR；播放用 URL 和 fids 没有跨适配器信任证明。
    sources.iter().flatten().find_map(|source| {
        let bytes = inline_bytes(source, "audio/", MAX_VOICE_BYTES)?;
        let header_len = [
            b"\x02#!SILK_V3".as_slice(),
            b"#!SILK_V3",
            b"#!AMR\n",
            b"#!AMR-WB\n",
        ]
        .into_iter()
        .find(|header| bytes.starts_with(header))?
        .len();
        (bytes.len() > header_len)
            .then(|| media_element("record", &format!("base64://{}", STANDARD.encode(bytes))))
    })
}

fn voice(sources: &[Option<&str>], merged: bool) -> Value {
    if merged {
        text(MERGED_VOICE)
    } else {
        checked_voice(sources).unwrap_or_else(|| text(UNSUPPORTED))
    }
}

pub fn checked_nonmedia(kind: &str, data: &Value) -> Option<Value> {
    Some(match kind {
        "text" => text(data["text"].as_str()?),
        "json" | "xml" => json!({"type":kind, "data":{"data":data["data"].as_str()?}}),
        "forward" => json!({"type":"forward", "data":{"id":data["id"].as_str()?}}),
        "face" | "rps" | "dice" | "poke" | "shake" => {
            // 只复用已知纯属性，未知字段可能是由下游解释的资源地址。
            let mut fields = serde_json::Map::new();
            for key in ["id", "type", "qlottie", "extra"] {
                if data[key].is_string() || data[key].is_number() {
                    fields.insert(key.to_owned(), data[key].clone());
                }
            }
            json!({"type":kind, "data":fields})
        }
        _ => return None,
    })
}

fn card(msg: &Message) -> Option<Value> {
    let code = msg.code.as_ref()?;
    let parsed = match code {
        Value::Object(_) => Some(code.clone()),
        Value::String(source) => serde_json::from_str::<Value>(source)
            .ok()
            .filter(Value::is_object),
        _ => None,
    };
    if let Some(mut parsed) = parsed {
        if parsed["app"] == "com.tencent.multimsg"
            && !parsed["extra"].is_string()
            && parsed
                .pointer("/meta/detail/resid")
                .and_then(Value::as_str)
                .is_some()
            && let Some(name) = parsed
                .pointer("/meta/detail/uniseq")
                .and_then(Value::as_str)
        {
            parsed["extra"] = json!(json!({"tsum":1,"filename":name}).to_string());
        }
        return Some(json!({"type":"json", "data":{"data":parsed.to_string()}}));
    }
    let source = code.as_str()?;
    roxmltree::Document::parse(source).ok()?;
    Some(json!({"type":"xml", "data":{"data":source}}))
}

fn raw_chain(msg: &Message, merged: bool) -> Option<Vec<Value>> {
    let raw = msg.raw_msg.as_ref()?;
    let source = match raw {
        Value::Array(items) if !items.is_empty() => items.as_slice(),
        Value::Object(_) => std::slice::from_ref(raw),
        _ => return None,
    };
    let count = |kind: &str| source.iter().filter(|item| item["type"] == kind).count();
    // 部分 Bridge 只保存图片段；有正文却缺文字时，按附件位置重新构造。
    if count("image") < msg.images.len()
        || (count("image") != 0
            && count("text") + count("at") + count("face") == 0
            && !msg.text.is_empty())
        || (msg.code.is_some() || msg.forward.is_some())
            && count("json") + count("xml") + count("forward") == 0
        || count("record") + count("file") + count("video") < msg.downloads.len()
    {
        return None;
    }
    let mut chain = Vec::new();
    let mut image_slot = 0;
    for item in source {
        let kind = item.get("type")?.as_str()?.trim();
        let data = item.get("data").unwrap_or(item);
        chain.push(match kind {
            "" => return None,
            "reply" => continue,
            "at" => {
                let target = &data["qq"];
                let user_id = target.as_i64().or_else(|| target.as_str()?.parse().ok());
                let name = data["text"].as_str().or_else(|| {
                    msg.mentions
                        .iter()
                        .find(|m| Some(m.user_id) == user_id)
                        .map(|m| m.text.as_str())
                });
                text(name.unwrap_or(if target == "all" {
                    "@全体成员"
                } else {
                    "@成员"
                }))
            }
            "image" => {
                let result = picture(
                    &[data["url"].as_str(), data["file"].as_str()],
                    msg.images.get(image_slot),
                );
                image_slot += 1;
                result
            }
            "record" => voice(&[data["file"].as_str(), data["url"].as_str()], merged),
            _ => checked_nonmedia(kind, data).unwrap_or_else(|| text(UNSUPPORTED)),
        });
    }
    (!chain.is_empty()).then_some(chain)
}

pub fn elements(msg: &Message, merged: bool) -> Vec<Value> {
    if let Some(card) = card(msg) {
        return vec![card];
    }
    if let Some(chain) = raw_chain(msg, merged) {
        return chain;
    }
    if let Some(face) = crate::chat::superface::parse(&msg.text) {
        let mut data = json!({"id":face.face_id, "qlottie":face.lottie_id.to_string()});
        if let Some(result) = face.result_id {
            data["extra"] = json!(json!({"lottieType":2,"resultId":result}).to_string());
        }
        return vec![json!({"type":"face", "data":data})];
    }
    let files = msg
        .wire
        .as_ref()
        .and_then(|wire| wire.as_object())
        .map_or_else(Vec::new, MessageFile::decode_list);
    let image_files: Vec<_> = files.iter().filter(|f| f.is_image()).collect();
    let image_files: Vec<_> = if image_files.is_empty() {
        msg.reply_files.iter().filter(|f| f.is_image()).collect()
    } else {
        image_files
    };
    let mut chain = Vec::new();
    let pic = |slot: usize| {
        picture(
            &[image_files.get(slot).map(|file| file.url.as_str())],
            msg.images.get(slot),
        )
    };
    if let Some(positions) =
        history::image_positions(msg).filter(|positions| positions.len() >= image_files.len())
    {
        for part in history::mixed_parts(msg.text.len(), positions) {
            match part {
                history::MixedPart::Text(range) => append_text(&mut chain, &msg.text[range], msg),
                history::MixedPart::Image(slot) => chain.push(pic(slot)),
            }
        }
    } else {
        append_text(&mut chain, &msg.text, msg);
        chain.extend((0..image_files.len().max(msg.images.len())).map(pic));
    }
    let downloads: Vec<_> = if files.is_empty() {
        msg.downloads.iter().collect()
    } else {
        files.iter().filter(|f| !f.is_image()).collect()
    };
    if downloads.is_empty() && msg.file.is_some() {
        chain.push(text(UNSUPPORTED));
    }
    for file in downloads {
        chain.push(
            if file.file_type.to_ascii_lowercase().starts_with("audio/") {
                voice(&[file.fid.as_deref(), Some(&file.url)], merged)
            } else {
                text(UNSUPPORTED)
            },
        );
    }
    if chain.is_empty() {
        chain.push(text("[消息]"));
    }
    chain
}
