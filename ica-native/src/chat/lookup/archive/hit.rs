//! 检索命中、日期范围与摘要格式。

use chrono::{DateTime, Local, NaiveDate};

use crate::chat::lookup::seek::Target;
use crate::model::{Message, Room};

#[derive(Clone)]
pub struct Hit {
    pub account: usize,
    pub room_id: i64,
    pub remote_room_id: i64,
    pub room_name: String,
    pub target: Target,
    pub remote_msg_id: String,
    pub author: String,
    pub sender_id: i64,
    pub time: i64,
    pub summary: Summary,
}

impl Hit {
    pub fn local(room: &Room, msg: &Message, keyword: &str) -> Self {
        Hit {
            account: room.account,
            room_id: room.id,
            remote_room_id: room.remote_id,
            room_name: room.name.clone(),
            target: Target::Local(msg.id),
            remote_msg_id: msg.remote_id.clone(),
            author: msg.author.clone(),
            sender_id: msg.sender_id,
            time: msg.timestamp_ms,
            summary: summary(&msg.text, msg.file.as_deref(), keyword),
        }
    }
}

#[derive(Clone)]
pub struct DateRange {
    pub start: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
}

impl DateRange {
    pub fn parse(start: &str, end: &str) -> Result<Self, &'static str> {
        let parse_one = |s: &str| {
            let s = s.trim();
            if s.is_empty() {
                return Ok(None);
            }
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .map(Some)
                .map_err(|_| "日期格式应为 YYYY-MM-DD")
        };
        let start = parse_one(start)?;
        let end = parse_one(end)?;
        if let (Some(a), Some(b)) = (start, end)
            && a > b
        {
            return Err("起始日期不能晚于结束日期");
        }
        Ok(Self { start, end })
    }

    /// Bridge 使用毫秒闭区间。按本地日历求边界，避免把夏令时切换日当成固定的 24 小时。
    pub fn bounds(&self) -> (Option<i64>, Option<i64>) {
        let start = self.start.and_then(|day| {
            Some(
                day.and_hms_opt(0, 0, 0)?
                    .and_local_timezone(Local)
                    .earliest()?
                    .timestamp_millis(),
            )
        });
        let end = self.end.and_then(|day| {
            Some(
                day.and_hms_milli_opt(23, 59, 59, 999)?
                    .and_local_timezone(Local)
                    .latest()?
                    .timestamp_millis(),
            )
        });
        (start, end)
    }

    pub fn is_unbounded(&self) -> bool {
        self.start.is_none() && self.end.is_none()
    }

    pub fn accepts(&self, time_ms: i64) -> bool {
        if self.is_unbounded() {
            return true;
        }
        if time_ms <= 0 {
            return false;
        }
        let Some(at) = DateTime::from_timestamp_millis(time_ms) else {
            return false;
        };
        let day = at.with_timezone(&Local).date_naive();
        self.start.is_none_or(|v| day >= v) && self.end.is_none_or(|v| day <= v)
    }
}

#[derive(Clone)]
pub struct Summary {
    pub text: String,
    pub emphasis: Option<std::ops::Range<usize>>,
}

// 选取包含命中词的片段。ASCII 大小写折叠不改变 UTF-8 字节偏移。
pub fn summary(text: &str, file: Option<&str>, keyword: &str) -> Summary {
    let find = |body: &str| {
        if keyword.is_empty() {
            None
        } else if keyword.bytes().any(|b| b.is_ascii_alphabetic()) {
            body.to_ascii_lowercase()
                .find(&keyword.to_ascii_lowercase())
        } else {
            body.find(keyword)
        }
    };
    let readable = crate::chat::history::readable(text);
    let mut body = if text.trim().is_empty() {
        file.unwrap_or("[附件]")
    } else {
        readable.as_ref()
    };
    let mut hit = find(body);
    if hit.is_none()
        && let Some(file) = file
        && let Some(at) = find(file)
    {
        body = file;
        hit = Some(at);
    }
    let mut text = String::new();
    let mut emphasis = None;
    let clean = |c: char| if c.is_whitespace() { ' ' } else { c };
    if let Some(at) = hit {
        let prefix = &body[..at];
        let start = if prefix.chars().nth(27).is_some() {
            text.push('…');
            prefix.char_indices().rev().nth(11).map_or(0, |(i, _)| i)
        } else {
            0
        };
        text.extend(prefix[start..].chars().map(clean));
        let begin = text.len();
        text.extend(body[at..at + keyword.len()].chars().take(180).map(clean));
        emphasis = Some(begin..text.len());
        body = &body[at + keyword.len()..];
    }
    let remaining = 180usize.saturating_sub(text.chars().count());
    text.extend(body.chars().take(remaining).map(clean));
    Summary { text, emphasis }
}

pub fn format_time(time_ms: i64) -> String {
    if time_ms <= 0 {
        return "未知时间".into();
    }
    DateTime::from_timestamp_millis(time_ms).map_or_else(
        || "未知时间".into(),
        |dt| {
            dt.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

pub fn matches_keyword(needle: &str, text: &str, file: Option<&str>) -> bool {
    if needle.is_empty() {
        return true;
    }
    text.to_lowercase().contains(needle) || file.is_some_and(|f| f.to_lowercase().contains(needle))
}
