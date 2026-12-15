//! 会话列表的单行摘要。实时消息、历史分页和服务端会话摘要都可能带 `<IcaAt>`
//! 原文，因此标记解析复用聊天正文的同一套规则，再按单行长度截断。

use std::borrow::Cow;
use std::fmt::Write as _;

use crate::{app::i18n::Text, chat::history::readable, model::Message};

/// 单行预览的字符上限；先解码标记再截断，标签不会占掉可见正文。
const PREVIEW_CHARS: usize = 80;
/// 群聊预览的发言人前缀最多占用的字符数，长昵称省略后仍给正文留出空间。
const SPEAKER_CHARS: usize = 12;

/// 没有可显示的正文时仍保留最后活动时间。
pub fn time(message: Option<&Message>, activity: i64) -> Option<Cow<'_, str>> {
    if let Some(m) = message.filter(|m| !m.time.is_empty()) {
        return Some(Cow::Borrowed(&m.time));
    }
    if activity <= 0 {
        return None;
    }
    let local = chrono::DateTime::from_timestamp_millis(activity)?.with_timezone(&chrono::Local);
    Some(Cow::Owned(local.format("%H:%M").to_string()))
}

/// 解码标记并截断成单行；整条超级表情先换成 `[表情名]`，其余仍按正文规则解码 `<IcaAt>` 等标记。
pub fn excerpt(text: &str) -> String {
    let decoded = match crate::chat::superface::summary(text) {
        Cow::Owned(summary) => summary,
        Cow::Borrowed(raw) => readable(raw).into_owned(),
    };
    decoded
        .trim_start()
        .chars()
        .take(PREVIEW_CHARS)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect()
}

/// 群聊预览的发言人前缀。私聊、系统消息、隐藏消息和空名不显示。
pub fn speaker(message: Option<&Message>, group: bool) -> Option<String> {
    let message = message?;
    (group
        && !message.system
        && !message.hidden
        && !message.recalled
        && !message.recall_revealed
        && !message.author.is_empty())
    .then(|| {
        let mut name: String = message.author.chars().take(SPEAKER_CHARS).collect();
        if message.author.chars().count() > SPEAKER_CHARS {
            name.push('…');
        }
        format!("{name}：")
    })
}

/// 无消息时回退到会话副标题；有消息时先给图片和文件提示，再接正文。
pub fn summary(message: Option<&Message>, fallback: &str, tr: &Text) -> String {
    let Some(last) = message else {
        return excerpt(fallback);
    };
    if last.recalled || last.recall_revealed {
        return "消息已撤回".into();
    }
    let mut s = String::new();
    if last.images.len() > 1 {
        let _ = write!(s, "[{} {}] ", last.images.len(), tr.images_suffix);
    } else if !last.images.is_empty() {
        s.push_str(tr.image);
        s.push(' ');
    }
    if let Some(file) = &last.file {
        let _ = write!(s, "{} {} ", tr.file, excerpt(file));
    }
    s.push_str(&excerpt(&last.text));
    s
}
