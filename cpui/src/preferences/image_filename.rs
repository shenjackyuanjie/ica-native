//! 图片保存名：根据已应用的偏好，以本地保存时间生成文件名主干。

use chrono::{
    DateTime, Local, TimeZone,
    format::{Item, StrftimeItems},
};
use ica_config::cpui::ImageFilename;
use std::fmt::{Display, Write};

use crate::model::Chat;

pub const DEFAULT_FORMAT: &str = ImageFilename::DEFAULT_FORMAT;
pub const READABLE_FORMAT: &str = "%Y-%m-%d_%H-%M-%S";
pub const MAX_FORMAT_BYTES: usize = 96;

pub fn image_filename_stem(chat: &Chat, base: &str) -> String {
    stem_at(&chat.preferences.image_filename, base, &Local::now())
}

pub fn stem_at<Tz: TimeZone>(prefs: &ImageFilename, base: &str, now: &DateTime<Tz>) -> String
where
    Tz::Offset: Display,
{
    if !prefs.timestamp {
        return base.to_owned();
    }
    let suffix = format_timestamp(now, &prefs.format)
        .unwrap_or_else(|| now.format(DEFAULT_FORMAT).to_string());
    format!("{base}-{suffix}")
}

pub fn format_timestamp<Tz: TimeZone>(now: &DateTime<Tz>, pattern: &str) -> Option<String>
where
    Tz::Offset: Display,
{
    if pattern.is_empty() || pattern.len() > MAX_FORMAT_BYTES || has_unsafe_char(pattern) {
        return None;
    }
    let items: Vec<_> = StrftimeItems::new(pattern).collect();
    if items.iter().any(|item| matches!(item, Item::Error))
        || !items
            .iter()
            .any(|item| matches!(item, Item::Numeric(..) | Item::Fixed(..)))
    {
        return None;
    }
    let mut out = String::new();
    write!(out, "{}", now.format_with_items(items.iter())).ok()?;
    if out.len() > MAX_FORMAT_BYTES
        || out.trim() != out
        || out.ends_with('.')
        || out.contains("..")
        || has_unsafe_char(&out)
    {
        return None;
    }
    Some(out)
}

fn has_unsafe_char(value: &str) -> bool {
    value.chars().any(|ch| {
        ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    })
}
