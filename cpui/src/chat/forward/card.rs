//! 沿用 Bridge 的 Forward / NestedForward 标记。只有展开当前层时才解析其子消息。

use std::{ops::Range, sync::Arc};

use serde_json::Value;

use crate::ica::types::message::{Message as Wire, protocol_bool};

const LABEL: &str = "[合并转发]";
// 卡片摘要在载入会话时同步生成；限制异常大内嵌消息的筛选和文本解析工作量。
// 这些限制不影响打开详情时读取的原始记录。
const INLINE_PREVIEW_SCAN: usize = 1024;
const INLINE_PREVIEW_BYTES: usize = 4096;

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

    /// 列表、复制等现有用途仍有可读占位；只替换已识别的转发段。
    pub fn summary(&self, content: &str) -> String {
        let Some((before, after)) = self
            .0
            .protocol_span
            .as_ref()
            .and_then(|span| content.get(..span.start).zip(content.get(span.end..)))
        else {
            return content.to_owned();
        };
        format!("{before}{LABEL}{after}")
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
    /// 解析时确认的协议段，起点也用于派生正文中定位唯一的占位标记。
    pub protocol_span: Option<Range<usize>>,
}

fn markers(text: &str) -> impl Iterator<Item = (Range<usize>, &str, bool)> {
    text.match_indices('[').filter_map(move |(offset, _)| {
        let rest = &text[offset..];
        let (body, nested) = if let Some(body) = rest.strip_prefix("[Forward: ") {
            (body, false)
        } else {
            (rest.strip_prefix("[NestedForward: ")?, true)
        };
        let end = body.find([']', '[', '\r', '\n'])?;
        let value = body[..end].trim();
        (!value.is_empty() && body.as_bytes()[end] == b']').then_some((
            offset..offset + rest.len() - body.len() + end + 1,
            value,
            nested,
        ))
    })
}

/// 气泡和转发详情共用：只省略这张卡自己生成的占位，不匹配用户输入的同形字样。
pub fn body_ranges(text: &str, card: Option<&Card>) -> [Range<usize>; 2] {
    if let Some(span) = card.and_then(|card| card.0.protocol_span.as_ref())
        && let Some(suffix) = text
            .get(span.start..)
            .and_then(|tail| tail.strip_prefix(LABEL))
    {
        let before = text[..span.start].trim_end_matches(['\r', '\n']);
        let after = suffix.trim_start_matches(['\r', '\n']);
        [0..before.len(), text.len() - after.len()..text.len()]
    } else {
        [0..text.len(), 0..0]
    }
}

fn field(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn preview_line(value: Option<&str>) -> Option<String> {
    let line = value?
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let text = crate::chat::history::readable(line);
    let line: String = text.trim().chars().take(160).collect();
    (!line.is_empty()).then_some(line)
}

fn inline_preview(row: &Value) -> Option<String> {
    // 摘要只读取文字与可见性，不解析附件，也不在聊天列表展开被隐藏的内容。
    if ["hide", "deleted", "flash"]
        .iter()
        .any(|&key| protocol_bool(&row[key]) == Some(true))
        || (row["_id"] == 0 && row["senderId"] == 0)
    {
        return None;
    }
    let raw = inline_preview_prefix(row["content"].as_str()?);
    let body = if !row["code"].is_null() && markers(raw).next().is_some() {
        LABEL.to_owned()
    } else if let Some(text) = preview_line(Some(raw)) {
        text
    } else if row["files"]
        .as_array()
        .is_some_and(|files| !files.is_empty())
    {
        "[图片或附件]".into()
    } else {
        return None;
    };
    let author = preview_line(row["username"].as_str().map(inline_preview_prefix));
    Some(match author {
        Some(author) => format!("{author}：{body}"),
        None => body,
    })
}

fn inline_preview_prefix(text: &str) -> &str {
    &text[..text.floor_char_boundary(INLINE_PREVIEW_BYTES)]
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
    fn metadata(code: &Value) -> (Self, Option<String>) {
        let mut data = Self::default();
        let mut legacy = None;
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
                return (data, None);
            }
            parsed = serde_json::from_str::<Value>(raw).unwrap_or_default();
            &parsed
        } else {
            code
        };
        if let Some(rows) = code.as_array() {
            data.preview = rows
                .iter()
                .take(INLINE_PREVIEW_SCAN)
                .filter_map(inline_preview)
                .take(4)
                .collect();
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
            if code["app"] == "com.tencent.multimsg" {
                legacy = legacy_preview(detail);
            }
        }
        (data, legacy)
    }
}

// 与 Electron formatForwardPreview 使用相同字段和顺序；只接受完整的标题 + 摘要块。
// 不使用界面截断或 @ 转换后的文字，也不按关键字/单行模糊匹配。
fn legacy_preview(detail: &Value) -> Option<String> {
    let title = detail["source"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| detail["title"].as_str())?;
    let mut lines = vec![title];
    lines.extend(detail["news"].as_array()?.iter().filter_map(|line| {
        line["text"]
            .as_str()
            .or_else(|| line.as_str())
            .filter(|s| !s.is_empty())
    }));
    (lines.len() >= 2
        && lines
            .iter()
            .all(|line| !line.trim().is_empty() && !line.contains(['\r', '\n'])))
    .then(|| lines.join("\n"))
}

fn legacy_start(before: &str, preview: &str) -> Option<usize> {
    let end = before.strip_suffix('\n')?;
    let prefix = end
        .strip_suffix('\r')
        .unwrap_or(end)
        .strip_suffix(preview)
        .or_else(|| {
            end.strip_suffix('\r')?
                .strip_suffix(&preview.replace('\n', "\r\n"))
        })?;
    (prefix.is_empty() || prefix.ends_with('\n')).then_some(prefix.len())
}

pub fn parse(wire: &Wire) -> Option<Card> {
    nested(wire, None)
}

pub fn nested(wire: &Wire, parent: Option<&str>) -> Option<Card> {
    if wire.code.is_null()
        || wire
            .code
            .as_str()
            .is_some_and(|code| code.trim().is_empty())
    {
        return None;
    }
    let (mut data, legacy) = Resource::metadata(&wire.code);
    let matches_resource = |value: &str, inner: bool| {
        if inner {
            data.file.as_deref() == Some(value)
        } else {
            data.id == value
        }
    };
    let (mut span, value, inner) = markers(&wire.content)
        .find(|(_, value, inner)| matches_resource(value, *inner))
        .or_else(|| markers(&wire.content).next())?;
    if matches_resource(value, inner)
        && let Some(preview) = legacy
        && let Some(start) = legacy_start(&wire.content[..span.start], &preview)
    {
        span.start = start;
    }
    data.protocol_span = Some(span);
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
