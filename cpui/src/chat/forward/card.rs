//! 沿用 Bridge 的 Forward / NestedForward 标记。只有展开当前层时才解析其子消息。

use std::sync::Arc;

use serde_json::{Value, json};

use crate::ica::types::message::Message as Wire;

/// 用同一个 Arc 区分原卡片和相同消息 ID 下重新下发的卡片。
#[derive(Clone)]
pub struct Card(pub Arc<Resource>);

impl Card {
    pub fn manual(res_id: String, file: Option<String>) -> Self {
        Self(Arc::new(Resource {
            id: res_id,
            file,
            ..Default::default()
        }))
    }
}

#[derive(Default)]
pub struct Resource {
    pub id: String,
    pub file: Option<String>,
    pub fallback: Option<String>,
    pub inline: Option<Vec<Value>>,
    pub preview: Vec<String>,
}

fn marker(text: &str) -> Option<(&str, &str, bool)> {
    ["[Forward:", "[NestedForward:"]
        .into_iter()
        .enumerate()
        .find_map(|(n, tag)| {
            let tail = &text[text.find(tag)?..];
            let end = tail.find(']')?;
            let value = tail[tag.len()..end].trim();
            (!value.is_empty()).then_some((&tail[..=end], value, n == 1))
        })
}

pub fn summary(text: &str) -> String {
    match marker(text) {
        Some((tag, _, _)) => text.replacen(tag, "[合并转发]", 1),
        None => text.to_owned(),
    }
}

fn field(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

impl Resource {
    fn preview(&mut self, text: &str) {
        let line: String = text.trim().chars().take(96).collect();
        if !line.is_empty() && self.preview.last() != Some(&line) {
            self.preview.push(line);
        }
    }

    fn metadata(code: &Value) -> Self {
        let mut data = Self::default();
        let parsed;
        let code = if let Some(raw) = code.as_str() {
            if raw.trim_start().starts_with('<') {
                if let Ok(doc) = roxmltree::Document::parse(raw) {
                    if let Some(node) = doc
                        .descendants()
                        .find(|n| n.has_attribute("m_resid") || n.has_attribute("m_fileName"))
                    {
                        data.id = field(node.attribute("m_resid")).unwrap_or_default();
                        data.file = field(node.attribute("m_fileName"));
                    }
                    for line in doc
                        .descendants()
                        .filter(|n| n.has_tag_name("title"))
                        .filter_map(|n| n.text())
                        .take(4)
                    {
                        data.preview(line);
                    }
                }
                return data;
            }
            parsed = serde_json::from_str::<Value>(raw).unwrap_or_default();
            &parsed
        } else {
            code
        };
        if let Some(rows) = code.as_array() {
            data.inline = Some(rows.clone());
        } else if let Some(detail) = code.pointer("/meta/detail") {
            data.id = field(detail["resid"].as_str()).unwrap_or_default();
            data.file = field(detail["uniseq"].as_str());
            if let Some(source) = detail["source"].as_str() {
                data.preview(source);
            }
            if let Some(lines) = detail["news"].as_array() {
                for line in lines.iter().filter_map(|n| n["text"].as_str()).take(3) {
                    data.preview(line);
                }
            }
        }
        data
    }
}

pub fn parse(wire: &Wire) -> Option<Card> {
    nested(wire, None)
}

pub fn nested(wire: &Wire, parent: Option<&str>) -> Option<Card> {
    if wire.deleted || wire.flash || (wire.hide && !wire.reveal) {
        return None;
    }
    let (_, value, inner) = marker(&wire.content)?;
    let mut data = Resource::metadata(&wire.code);
    if inner {
        data.file.get_or_insert_with(|| value.to_owned());
        if let Some(parent) = parent {
            if !data.id.is_empty() && data.id != parent {
                data.fallback = Some(data.id);
            }
            data.id = parent.to_owned();
        }
        if data.id.is_empty() && data.inline.is_none() {
            return None;
        }
    } else {
        if data.id.is_empty() {
            data.id = value.to_owned();
        }
        data.file = None;
    }
    Some(Card(Arc::new(data)))
}

/// 开发组里的离线卡片也走内联消息解析、引用跳转和嵌套导航。
pub fn demo() -> Card {
    Card(Arc::new(Resource {
        id: "demo-input".into(),
        preview: vec![
            "白描 · 输入体验验收".into(),
            "许帆：中文和换行都通过了。".into(),
        ],
        inline: Some(vec![
            json!({"_id":"a", "username":"许帆", "time":1_760_000_000, "content":"中文和换行都通过了。"}),
            json!({"_id":"b", "username":"阿遥", "time":1_760_000_030, "content":"详细步骤在这里。",
                "replyMessage":{"_id":"a", "username":"许帆", "content":"中文和换行都通过了。"}}),
            json!({"_id":"c", "username":"陈安", "time":1_760_000_060, "content":"[NestedForward: steps]", "code":[
                {"_id":"1", "username":"许帆", "time":1_759_999_900, "content":"选词确认后，草稿还在。"},
                {"_id":"2", "username":"许帆", "time":1_759_999_940, "content":"Shift + Enter 可以换行。",
                 "file":{"type":"text/plain", "name":"键盘验收.txt"}}
            ]}),
        ]),
        ..Default::default()
    }))
}
