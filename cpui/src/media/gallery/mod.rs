//! 会话相册：按当前会话汇总图片、动图、视频与文件，提供分类、月份筛选与原文定位跳转。

pub mod view;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use chrono::{DateTime, Local};
use cpui::AppControl;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ica::{BridgeEvent, IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Picture, Room};

pub use crate::media::gallery::view::show;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    #[default]
    All,
    Image,
    Sticker,
    Animated,
    Video,
    File,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Image,
    Animated,
    Video,
    File,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "图片",
            Self::Animated => "动图",
            Self::Video => "视频",
            Self::File => "文件",
        }
    }
}

#[derive(Clone)]
pub struct Entry {
    pub local_msg_id: Option<u64>,
    pub remote_msg_id: String,
    pub slot: Option<usize>,
    pub kind: Kind,
    pub month: String,
    pub time_label: String,
    pub timestamp_ms: i64,
    pub author: String,
    pub name: String,
    pub picture: Option<Picture>,
    pub from_loaded: bool,
}

impl Entry {
    pub fn matches(&self, category: Category, month: Option<&str>) -> bool {
        if month.is_some_and(|month| month != self.month) {
            return false;
        }
        match category {
            Category::All => true,
            Category::Image => self.picture.as_ref().is_some_and(|pic| !pic.sticker),
            Category::Sticker => self.picture.as_ref().is_some_and(|pic| pic.sticker),
            Category::Animated => self.kind == Kind::Animated,
            Category::Video => self.kind == Kind::Video,
            Category::File => self.kind == Kind::File,
        }
    }
}

#[derive(Default)]
pub struct Gallery {
    pub open: bool,
    pub opening: bool,
    pub owner: Option<(usize, i64, i64)>,
    pub category: Category,
    pub month: Option<String>,
    pub remote_loading: bool,
    pub remote_has_more: bool,
    pub remote_offset: usize,
    pub remote_entries: Vec<Entry>,
    pub seen_remote: HashSet<String>,
    pub notice: Option<String>,
    pub pending_batch_save: Option<(usize, i64)>,
}

impl Gallery {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {}

    pub fn reset(&mut self, account: usize, _removed: bool) {
        if self.owner.is_some_and(|(acc, _, _)| acc == account) {
            self.remote_loading = false;
            self.remote_entries.clear();
            self.seen_remote.clear();
            self.remote_offset = 0;
            self.remote_has_more = false;
            self.notice = None;
        }
    }
}

pub fn open(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let key = (room.account, room.id, room.remote_id);
    if chat.gallery.owner != Some(key) {
        chat.gallery.owner = Some(key);
        chat.gallery.month = None;
        chat.gallery.remote_loading = false;
        chat.gallery.remote_has_more = chat.bridge.is_some();
        chat.gallery.remote_offset = 0;
        chat.gallery.remote_entries.clear();
        chat.gallery.seen_remote.clear();
        chat.gallery.notice = None;
    }
    chat.gallery.open = true;
    chat.gallery.opening = true;
}

fn month_key(ts_ms: i64) -> String {
    if ts_ms <= 0 {
        return "未知月份".into();
    }
    DateTime::from_timestamp_millis(ts_ms).map_or_else(
        || "未知月份".into(),
        |dt| dt.with_timezone(&Local).format("%Y年%m月").to_string(),
    )
}

fn time_text(ts_ms: i64, fallback: &str) -> String {
    if ts_ms <= 0 {
        return fallback.to_owned();
    }
    DateTime::from_timestamp_millis(ts_ms).map_or_else(
        || fallback.to_owned(),
        |dt| dt.with_timezone(&Local).format("%m/%d %H:%M").to_string(),
    )
}

fn is_gif(pic: &Picture) -> bool {
    if let Some(bytes) = &pic.bytes {
        return bytes.starts_with(b"GIF8");
    }
    pic.gif
}

fn is_video(file_type: &str, name: &str) -> bool {
    let ft = file_type.to_ascii_lowercase();
    if ft.starts_with("video/") || ft == "video" {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    [".mp4", ".mov", ".mkv", ".webm", ".avi", ".flv"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn is_audio(file_type: &str, name: &str) -> bool {
    let ft = file_type.to_ascii_lowercase();
    if ft.starts_with("audio/") || ft == "record" || ft == "audio" {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    [".amr", ".silk", ".mp3", ".wav", ".ogg", ".flac", ".m4a"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

pub fn collect_entries(room: &Room, remote_entries: &[Entry]) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut seen_remote_ids = HashSet::new();

    for msg in room.messages.iter().rev() {
        // 本地撤回或隐藏的记录同样覆盖远端旧副本。
        if !msg.remote_id.is_empty() {
            seen_remote_ids.insert(msg.remote_id.clone());
        }
        if msg.system || msg.hidden {
            continue;
        }
        let month = month_key(msg.timestamp_ms);
        let t = time_text(msg.timestamp_ms, &msg.time);

        for (slot, pic) in msg.images.iter().enumerate() {
            let kind = if is_gif(pic) {
                Kind::Animated
            } else {
                Kind::Image
            };
            entries.push(Entry {
                local_msg_id: Some(msg.id),
                remote_msg_id: msg.remote_id.clone(),
                slot: Some(slot),
                kind,
                month: month.clone(),
                time_label: t.clone(),
                timestamp_ms: msg.timestamp_ms,
                author: msg.author.clone(),
                name: format!("图片 #{}", slot + 1),
                picture: Some(pic.clone()),
                from_loaded: true,
            });
        }

        if !msg.downloads.is_empty() {
            for dl in &msg.downloads {
                let name = dl.name.clone().unwrap_or_else(|| "附件".to_owned());
                if is_audio(&dl.file_type, &name) {
                    continue;
                }
                let kind = if is_video(&dl.file_type, &name) {
                    Kind::Video
                } else {
                    Kind::File
                };
                entries.push(Entry {
                    local_msg_id: Some(msg.id),
                    remote_msg_id: msg.remote_id.clone(),
                    slot: None,
                    kind,
                    month: month.clone(),
                    time_label: t.clone(),
                    timestamp_ms: msg.timestamp_ms,
                    author: msg.author.clone(),
                    name,
                    picture: None,
                    from_loaded: true,
                });
            }
        } else if let Some(file) = &msg.file
            && !is_audio("", file)
        {
            let kind = if is_video("", file) {
                Kind::Video
            } else {
                Kind::File
            };
            entries.push(Entry {
                local_msg_id: Some(msg.id),
                remote_msg_id: msg.remote_id.clone(),
                slot: None,
                kind,
                month: month.clone(),
                time_label: t.clone(),
                timestamp_ms: msg.timestamp_ms,
                author: msg.author.clone(),
                name: file.clone(),
                picture: None,
                from_loaded: true,
            });
        }
    }

    for extra in remote_entries {
        if extra.remote_msg_id.is_empty() || !seen_remote_ids.contains(&extra.remote_msg_id) {
            entries.push(extra.clone());
        }
    }

    entries.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp_ms));
    entries
}

pub fn request_more(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    if chat.bridge.is_none() || chat.gallery.remote_loading {
        return;
    }
    let remote_id = room.remote_id;
    let offset = chat.gallery.remote_offset;
    let account_uid = chat.account_uid(room.account);
    chat.gallery.remote_loading = true;
    chat.gallery.notice = None;
    let ok = chat.send_command(
        account_uid,
        IcaCommand::SocketApiCall {
            event: "fetchImageMessages".into(),
            args: vec![json!(remote_id), json!(offset), Value::Null],
            expect_ack: true,
        },
    );
    if !ok {
        chat.gallery.remote_loading = false;
        chat.gallery.notice = Some("无法请求服务端相册，请检查 Bridge 连接".into());
    }
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let Some((owner_acc, _, owner_remote)) = chat.gallery.owner else {
        return;
    };
    if chat.account_uid(owner_acc) != Some(uin)
        && event.bridge_key.parse::<usize>().ok() != Some(owner_acc)
    {
        return;
    }
    let name = event.name();
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    match name {
        "socketApiResponse" if data["event"].as_str() == Some("fetchImageMessages") => {
            if !chat.gallery.remote_loading {
                return;
            }
            chat.gallery.remote_loading = false;
            let raw_list = data["ack"].as_array().and_then(|arr| {
                if arr.len() == 1 && arr[0].is_array() {
                    arr[0].as_array()
                } else {
                    Some(arr)
                }
            });
            let Some(items) = raw_list else {
                chat.gallery.remote_has_more = false;
                return;
            };
            let mut added = 0usize;
            let mut raw_count = 0usize;
            for item in items {
                let Ok(wire) = WireMessage::deserialize(item) else {
                    continue;
                };
                raw_count += 1;
                if wire.deleted
                    || wire.flash
                    || (wire.hide && !wire.reveal)
                    || wire.msg_id.is_empty()
                    || !chat.gallery.seen_remote.insert(wire.msg_id.clone())
                {
                    continue;
                }
                let ts_ms = wire.time.timestamp_millis();
                let month = month_key(ts_ms);
                let t = time_text(ts_ms, &wire.time_text);
                let mut remaining = crate::model::MAX_TOTAL_BYTES;
                let mut stickers = crate::media::visual::stickers(item);
                for (slot, file) in wire.files.iter().enumerate() {
                    let kind = file.file_type.to_ascii_lowercase();
                    if kind == "image" || kind.starts_with("image/") {
                        let mut pic = crate::bridge::picture(&file.url, &mut remaining);
                        pic.sticker = stickers.next().unwrap_or(pic.sticker);
                        pic.gif = kind == "image/gif"
                            || file
                                .name
                                .as_deref()
                                .is_some_and(|n| n.to_ascii_lowercase().ends_with(".gif"));
                        let e_kind = if is_gif(&pic) {
                            Kind::Animated
                        } else {
                            Kind::Image
                        };
                        chat.gallery.remote_entries.push(Entry {
                            local_msg_id: None,
                            remote_msg_id: wire.msg_id.clone(),
                            slot: Some(slot),
                            kind: e_kind,
                            month: month.clone(),
                            time_label: t.clone(),
                            timestamp_ms: ts_ms,
                            author: wire.sender_name.clone(),
                            name: file
                                .name
                                .clone()
                                .unwrap_or_else(|| format!("图片 #{}", slot + 1)),
                            picture: Some(pic),
                            from_loaded: false,
                        });
                        added += 1;
                    }
                }
            }
            chat.gallery.remote_offset += raw_count;
            chat.gallery.remote_has_more = raw_count >= 20;
            if added == 0 && raw_count == 0 {
                chat.gallery.notice = Some("没有更多远端图片记录".into());
            }
            let _ = owner_remote;
        }
        "commandFailed"
            if data["kind"].as_str() == Some("socketApiCall")
                && data["event"].as_str() == Some("fetchImageMessages") =>
        {
            chat.gallery.remote_loading = false;
            chat.gallery.notice = Some("拉取服务端相册失败，请稍后重试".into());
        }
        _ => {}
    }
}

pub fn save_gallery_images(folder: &Path, entries: &[Entry]) -> Result<usize, &'static str> {
    let mut saved = 0usize;
    for (idx, entry) in entries.iter().enumerate() {
        let Some(bytes) = entry.picture.as_ref().and_then(|p| p.bytes.as_deref()) else {
            continue;
        };
        let ext = match image::guess_format(bytes) {
            Ok(image::ImageFormat::Png) => "png",
            Ok(image::ImageFormat::Gif) => "gif",
            Ok(image::ImageFormat::WebP) => "webp",
            _ => "jpg",
        };
        let base = format!("ica-{}-{}.{}", entry.timestamp_ms.max(0), idx + 1, ext);
        let mut target = folder.join(&base);
        let mut serial = 1usize;
        while target.exists() && serial < 1000 {
            target = folder.join(format!(
                "ica-{}-{}-{serial}.{ext}",
                entry.timestamp_ms.max(0),
                idx + 1
            ));
            serial += 1;
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|_| "无法写入选定目录，请检查权限")?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| "保存图片时写入失败")?;
        saved += 1;
    }
    Ok(saved)
}
