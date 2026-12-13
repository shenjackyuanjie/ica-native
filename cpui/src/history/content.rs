//! 与原版 message_card 的标记约定相同。普通文字借用原串，缺资源或残缺标记不丢字。

use crate::{face_data, ica::types::message::Mention};
use linkify::{LinkFinder, LinkKind};
use std::borrow::Cow;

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
    let mut out = String::new();
    let mut prev: Option<char> = None;
    let mut changed = false;
    for (i, ch) in text.char_indices() {
        if let Some(p) = prev
            && ((is_cjk(p) && is_ans(ch)) || (is_ans(p) && is_cjk(ch)))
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

fn marker<'a>(tail: &'a str, mentions: &[Mention]) -> Option<(Part<'a>, usize)> {
    if let Some(body) = tail.strip_prefix("[Face: ") {
        let end = body.bytes().take(6).position(|b| b == b']')?;
        let id = body[..end].parse::<u16>().ok()?;
        let len = tail.len() - body.len() + end + 1;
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

// 沿用原版 ASCII 分段策略，避免把中文标点和紧邻 URL 的正文拼进目标。
fn links<'a>(parts: &mut Vec<Part<'a>>, text: &'a str) {
    let mut cursor = 0;
    if text.contains('.') || text.contains("://") {
        let mut finder = LinkFinder::new();
        finder.kinds(&[LinkKind::Url]).url_must_have_scheme(false);
        let mut offset = 0;
        for run in text.split_inclusive(|c: char| !c.is_ascii()) {
            let ascii = run.trim_end_matches(|c: char| !c.is_ascii());
            if ascii.contains('.') || ascii.contains("://") {
                for link in finder.links(ascii) {
                    let first = offset + link.start();
                    let last = offset + link.end();
                    let label = &text[first..last];
                    if target(label).is_none() {
                        continue;
                    }
                    if first > cursor {
                        parts.push(Part::Text(&text[cursor..first]));
                    }
                    parts.push(Part::Link(label));
                    cursor = last;
                }
            }
            offset += run.len();
        }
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

// 与 src/app/chat/mod.rs 使用相同的一层解码，不把消息里的实体重新解释成标记。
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
