//! 转发使用 Bridge 的 OneBot 形状消息链，不把来源会话的 @ 和引用发送到目标。

#[cfg(test)]
#[path = "tests/forward_payload.rs"]
mod tests;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::chat::history::{self, Part};
use crate::ica::types::files::MessageFile;
use crate::model::{Message, Picture};

const UNSUPPORTED: &str = "该文件不支持转发";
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

fn image(file: &str) -> Value {
    if file.starts_with("data:image/")
        && let Some((_, encoded)) = file.split_once(";base64,")
    {
        return json!({"type":"image", "data":{"file":format!("base64://{encoded}"), "type":"image"}});
    }
    json!({"type":"image", "data":{"file":file, "type":"image"}})
}

fn picture(file: Option<&MessageFile>, pic: Option<&Picture>) -> Value {
    if let Some(file) = file.filter(|f| !f.url.is_empty()) {
        return image(&file.url);
    }
    if let Some(bytes) = pic.and_then(|p| p.bytes.as_ref()) {
        return image(&format!("base64://{}", STANDARD.encode(bytes)));
    }
    if let Some(url) = pic.and_then(|p| {
        p.remote
            .as_ref()
            .map(|r| r.source_url())
            .or(p.external.as_deref())
    }) {
        return image(url);
    }
    text("[图片不可用]")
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
                if let Some(url) = data["url"].as_str().filter(|s| !s.is_empty()) {
                    image(url)
                } else {
                    item.clone()
                }
            }
            "record" if merged => text(MERGED_VOICE),
            "file" | "video" => text(UNSUPPORTED),
            _ if item.get("data").is_none() => {
                let mut data = item.as_object()?.clone();
                data.remove("type");
                json!({"type":kind, "data":data})
            }
            _ => item.clone(),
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
        .map(MessageFile::decode_list)
        .unwrap_or_default();
    let image_files: Vec<_> = files.iter().filter(|f| f.is_image()).collect();
    let image_files: Vec<_> = if image_files.is_empty() {
        msg.reply_files.iter().filter(|f| f.is_image()).collect()
    } else {
        image_files
    };
    let mut chain = Vec::new();
    let pic = |slot| picture(image_files.get(slot).copied(), msg.images.get(slot));
    if let Some(positions) =
        history::image_positions(msg).filter(|positions| positions.len() >= image_files.len())
    {
        let mut start = 0;
        for (offset, slot) in positions {
            append_text(&mut chain, &msg.text[start..offset], msg);
            chain.push(pic(slot));
            start = offset;
        }
        append_text(&mut chain, &msg.text[start..], msg);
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
                if merged {
                    text(MERGED_VOICE)
                } else if let Some(fid) = file.fid.as_deref().filter(|s| !s.is_empty()) {
                    json!({"type":"record", "data":{"file":fid}})
                } else {
                    text(UNSUPPORTED)
                }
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
