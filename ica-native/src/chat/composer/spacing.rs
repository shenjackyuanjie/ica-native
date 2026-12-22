//! 发送正文按显示端同一套 Pangu 规则补空格。
//!
//! 只处理显式新发的正文：@ 可见文本、表情标记与链接内部原样保留，协议仍按
//! 原可见文本寻址；编辑重发、+1、转发与引用都走别的路径，不经过这里。

use crate::chat::history::pangu_skipping;
use crate::ica::types::message::Mention;
use crate::model::Message;
use std::{borrow::Cow, ops::Range};

/// 表情标记 [Face: N] 的字节区间：整段保留，避免标记内部被插空格。
fn face_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find("[Face: ") {
        let start = cursor + offset;
        let head = start + "[Face: ".len();
        let Some(len) = text[head..].find(']') else {
            break;
        };
        let end = head + len + 1;
        if len > 0 && text[head..head + len].bytes().all(|b| b.is_ascii_digit()) {
            spans.push(start..end);
        }
        cursor = end;
    }
    spans
}

/// 已选成员的可见文本区间：长的先匹配，避免短名字吃掉长名字的一部分。
fn mention_spans(text: &str, mentions: &[Mention]) -> Vec<Range<usize>> {
    let mut labels = mentions
        .iter()
        .map(|mention| mention.text.as_str())
        .filter(|label| !label.is_empty())
        .collect::<Vec<_>>();
    labels.sort_by_key(|label| std::cmp::Reverse(label.len()));
    let mut spans: Vec<Range<usize>> = Vec::new();
    for label in labels {
        for (start, token) in text.match_indices(label) {
            let range = start..start + token.len();
            if spans
                .iter()
                .all(|taken| taken.end <= range.start || taken.start >= range.end)
            {
                spans.push(range);
            }
        }
    }
    spans
}

/// 发送端保护整段链接：从 `http(s)://` 或 `www.` 起，到空白或常见分隔符为止。
///
/// 显示端的 link_spans 按 ASCII 分段，含中文的路径会被提前截断；寻址保护要用整段。
fn url_spans(text: &str) -> Vec<Range<usize>> {
    const STOPS: [char; 24] = [
        '，', '。', '、', '；', '：', '！', '？', '（', '）', '「', '」', '《', '》', '"', '\'',
        '<', '>', '`', '[', ']', '【', '】', '〔', '〕',
    ];
    let mut spans = Vec::new();
    let mut cursor = 0;
    while cursor < text.len() {
        let rest = &text[cursor..];
        let Some((at, scheme)) = ["http://", "https://", "www."]
            .iter()
            .filter_map(|p| rest.find(p).map(|i| (i, p.len())))
            .min_by_key(|(i, _)| *i)
        else {
            break;
        };
        let start = cursor + at;
        let body = &text[start..];
        let end = body
            .char_indices()
            .find(|(_, c)| c.is_whitespace() || STOPS.contains(c))
            .map_or(body.len(), |(i, _)| i);
        if end > scheme {
            spans.push(start..start + end);
        }
        cursor = start + end.max(scheme);
    }
    spans
}

/// 补空格：只在保留区间之外的中英文、数字交界处插入。
pub fn spaced<'a>(text: &'a str, mentions: &[Mention]) -> Cow<'a, str> {
    let mut keep = url_spans(text);
    keep.extend(face_spans(text));
    keep.extend(crate::chat::superface::spans(text));
    keep.extend(mention_spans(text, mentions));
    pangu_skipping(text, &keep)
}

/// 只转换显式新发的正文；`enabled` 为假时原样返回，草稿本身不被修改。
pub fn outgoing(message: Message, enabled: bool) -> Message {
    if !enabled {
        return message;
    }
    Message {
        text: spaced(&message.text, &message.mentions).into_owned(),
        ..message
    }
}
