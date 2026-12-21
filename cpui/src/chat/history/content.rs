//! 与原版 message_card 的标记约定相同。普通文字借用原串，缺资源或残缺标记不丢字。

use crate::{chat::face_data, ica::types::message::Mention};
use linkify::{LinkFinder, LinkKind};
use std::{borrow::Cow, ops::Range};

const FACE_PREFIX: &str = "[Face: ";

pub enum Part<'a> {
    Text(&'a str),
    Link(&'a str),
    At(i64, Cow<'a, str>),
    Face(u16, &'a str),
}

pub fn parse<'a>(text: &'a str, mentions: &[Mention]) -> Vec<Part<'a>> {
    parse_with(text, mentions, true)
}

pub fn parse_with<'a>(text: &'a str, mentions: &[Mention], detect_links: bool) -> Vec<Part<'a>> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (at, _) in text.match_indices(['<', '[', '@']) {
        if at < start {
            continue;
        }
        let tail = &text[at..];
        if let Some((part, len)) = marker(tail, mentions) {
            if detect_links {
                links(&mut parts, &text[start..at]);
            } else if start < at {
                parts.push(Part::Text(&text[start..at]));
            }
            parts.push(part);
            start = at + len;
        }
    }
    if detect_links {
        links(&mut parts, &text[start..]);
    } else if start < text.len() {
        parts.push(Part::Text(&text[start..]));
    }
    parts
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

fn is_ans(c: char) -> bool {
    c.is_ascii_alphanumeric()
}

/// 在中文与英文/数字之间自动补空格（G07 Pangu 排版）。
pub fn pangu(text: &str) -> Cow<'_, str> {
    pangu_skipping(text, &[])
}

/// 同上，但 keep 覆盖的字节区间内部不插空格。
///
/// 发送端用它保住协议寻址：@ 可见文本、表情标记与链接内部原样保留，
/// 只在区间边界上按中英文规则补空格。
pub fn pangu_skipping<'a>(text: &'a str, keep: &[Range<usize>]) -> Cow<'a, str> {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    let mut changed = false;
    for (i, ch) in text.char_indices() {
        if let Some(p) = prev
            && ((is_cjk(p) && is_ans(ch)) || (is_ans(p) && is_cjk(ch)))
            && !keep.iter().any(|r| r.start < i && i < r.end)
        {
            if !changed {
                out.push_str(&text[..i]);
                changed = true;
            }
            out.push(' ');
        }
        if changed {
            out.push(ch);
        }
        prev = Some(ch);
    }
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}

/// 只解析协议标记，是否有对应素材由显示场景决定。
pub fn face_marker(tail: &str) -> Option<(u16, usize)> {
    let body = tail.strip_prefix(FACE_PREFIX)?;
    let end = body.bytes().take(6).position(|b| b == b']')?;
    let id = body[..end].parse::<u16>().ok()?;
    Some((id, FACE_PREFIX.len() + end + 1))
}

fn marker<'a>(tail: &'a str, mentions: &[Mention]) -> Option<(Part<'a>, usize)> {
    if let Some((id, len)) = face_marker(tail) {
        return face_data::has_face(id).then_some((Part::Face(id, &tail[..len]), len));
    }
    if tail.starts_with('@') {
        let mention = mentions
            .iter()
            .filter(|m| m.user_id > 0 && !m.text.is_empty() && tail.starts_with(&m.text))
            .max_by_key(|m| m.text.len())?;
        let len = mention.text.len();
        return Some((Part::At(mention.user_id, Cow::Borrowed(&tail[..len])), len));
    }
    let (body, close, legacy) = if let Some(rest) = tail.strip_prefix("<IcaAt qq=") {
        (rest, "</IcaAt>", false)
    } else {
        (
            tail.strip_prefix("<IcalinguaAt qq=")?,
            "</IcalinguaAt>",
            true,
        )
    };
    let end = body.bytes().take(20).position(|b| b == b'>')?;
    let id = body[..end].parse::<i64>().ok().filter(|id| *id > 0)?;
    let encoded = &body[end + 1..];
    let len = encoded.find('<')?;
    if len == 0 || !encoded[len..].starts_with(close) {
        return None;
    }
    let value = &encoded[..len];
    let name = if legacy {
        urlencoding::decode(value).unwrap_or(Cow::Borrowed(value))
    } else {
        decode_xml_entities(value)
    };
    Some((
        Part::At(id, name),
        tail.len() - encoded.len() + len + close.len(),
    ))
}

/// 摘要的字符上限不应留下半个 QQ 表情标记；原本残缺的文字不做解释。
pub fn face_safe_prefix(text: &str, limit: usize) -> &str {
    let Some((end, _)) = text.char_indices().nth(limit) else {
        return text;
    };
    let kept = &text[..end];
    if let Some(start) = kept.rfind('[')
        && text[start..].starts_with(FACE_PREFIX)
        && text[start..]
            .find(']')
            .is_some_and(|close| start + close >= end)
    {
        return &text[..start];
    }
    kept
}

// 沿用原版 ASCII 分段策略，避免把中文标点和紧邻 URL 的正文拼进目标。
pub fn link_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    if !(text.contains('.') || text.contains("://")) {
        return spans;
    }
    let mut finder = LinkFinder::new();
    finder.kinds(&[LinkKind::Url]).url_must_have_scheme(false);
    let mut offset = 0;
    for run in text.split_inclusive(|c: char| !c.is_ascii()) {
        let ascii = run.trim_end_matches(|c: char| !c.is_ascii());
        if ascii.contains('.') || ascii.contains("://") {
            for link in finder.links(ascii) {
                let first = offset + link.start();
                let last = offset + link.end();
                if target(&text[first..last]).is_some() {
                    spans.push(first..last);
                }
            }
        }
        offset += run.len();
    }
    spans
}

fn links<'a>(parts: &mut Vec<Part<'a>>, text: &'a str) {
    let mut cursor = 0;
    for span in link_spans(text) {
        if span.start > cursor {
            parts.push(Part::Text(&text[cursor..span.start]));
        }
        parts.push(Part::Link(&text[span.start..span.end]));
        cursor = span.end;
    }
    if cursor < text.len() {
        parts.push(Part::Text(&text[cursor..]));
    }
}

pub fn readable(text: &str) -> Cow<'_, str> {
    if !text.contains("<Ica") {
        return Cow::Borrowed(text);
    }
    let mut output = String::with_capacity(text.len());
    for part in parse(text, &[]) {
        match part {
            Part::At(_, name) => output.push_str(&name),
            Part::Face(_, s) | Part::Text(s) | Part::Link(s) => output.push_str(s),
        }
    }
    Cow::Owned(output)
}

pub fn target(label: &str) -> Option<reqwest::Url> {
    if label.len() > 4096 || label.contains('\\') || label.chars().any(char::is_control) {
        return None;
    }
    let address = if label.contains("://") {
        Cow::Borrowed(label)
    } else {
        Cow::Owned(format!("https://{label}"))
    };
    let url = reqwest::Url::parse(&address).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

// 只解码一层，不把消息里的实体重新解释成标记。
/// 解码 ICA 新版 `<IcaAt>` 中使用的 XML 文本实体；只解码一层，避免把用户原文二次解释。
fn decode_xml_entities(value: &str) -> Cow<'_, str> {
    if !value.contains('&') {
        return Cow::Borrowed(value);
    }
    let mut decoded = String::with_capacity(value.len());
    let mut remaining = value;
    while let Some(start) = remaining.find('&') {
        decoded.push_str(&remaining[..start]);
        let tail = &remaining[start..];
        let Some(end) = tail.find(';') else {
            decoded.push_str(tail);
            return Cow::Owned(decoded);
        };
        let entity = &tail[..=end];
        let replacement = match entity {
            "&amp;" => Some('&'),
            "&lt;" => Some('<'),
            "&gt;" => Some('>'),
            "&quot;" => Some('"'),
            "&apos;" => Some('\''),
            _ => entity
                .strip_prefix("&#x")
                .or_else(|| entity.strip_prefix("&#X"))
                .and_then(|number| number.strip_suffix(';'))
                .and_then(|number| u32::from_str_radix(number, 16).ok())
                .and_then(char::from_u32)
                .or_else(|| {
                    entity
                        .strip_prefix("&#")
                        .and_then(|number| number.strip_suffix(';'))
                        .and_then(|number| number.parse::<u32>().ok())
                        .and_then(char::from_u32)
                }),
        };
        if let Some(replacement) = replacement {
            decoded.push(replacement);
        } else {
            decoded.push_str(entity);
        }
        remaining = &tail[end + 1..];
    }
    decoded.push_str(remaining);
    Cow::Owned(decoded)
}
