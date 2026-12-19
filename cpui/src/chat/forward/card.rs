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
    pub title: Option<String>,
    pub preview: Vec<String>,
    pub footer: Option<String>,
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

fn preview_line(value: Option<&str>) -> Option<String> {
    let text = crate::chat::history::readable(value?);
    let line: String = text.trim().chars().take(160).collect();
    (!line.is_empty()).then_some(line)
}

fn footer(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    let value = value
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'))
        .unwrap_or(value);
    preview_line(Some(value))
}

impl Resource {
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
                    let root = doc.root_element();
                    let mut titles = root
                        .descendants()
                        .filter(|node| node.has_tag_name("title"))
                        .filter_map(|node| preview_line(node.text()));
                    data.title = titles.next();
                    data.preview = titles.take(4).collect();
                    data.footer = root
                        .descendants()
                        .filter(|node| node.has_tag_name("summary"))
                        .find_map(|node| footer(node.text()))
                        .or_else(|| footer(root.attribute("brief")));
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
            data.title = preview_line(detail["source"].as_str())
                .or_else(|| preview_line(detail["title"].as_str()));
            if let Some(lines) = detail["news"].as_array() {
                data.preview = lines
                    .iter()
                    .filter_map(|line| {
                        preview_line(line["text"].as_str().or_else(|| line.as_str()))
                    })
                    .take(4)
                    .collect();
            }
            data.footer = footer(detail["summary"].as_str())
                .or_else(|| footer(code["prompt"].as_str()))
                .or_else(|| footer(code["desc"].as_str()));
        }
        data
    }
}

pub fn parse(wire: &Wire) -> Option<Card> {
    nested(wire, None)
}

pub fn nested(wire: &Wire, parent: Option<&str>) -> Option<Card> {
    let (_, value, inner) = marker(&wire.content)?;
    let mut data = Resource::metadata(&wire.code);
    if inner || (parent.is_some() && data.file.is_some()) {
        if inner {
            data.file.get_or_insert_with(|| value.to_owned());
        } else if data.id.is_empty() {
            data.id = value.to_owned();
        }
        // Electron 对详情里的带文件名卡片先查父资源，独立资源留作回退。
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
        title: Some("白描 · 输入体验验收".into()),
        preview: vec!["许帆：中文和换行都通过了。".into()],
        footer: Some("查看 3 条转发消息".into()),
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
