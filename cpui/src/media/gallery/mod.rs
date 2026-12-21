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
use crate::model::{Chat, MAX_IMAGES, MAX_TOTAL_BYTES, Message, Picture, Room};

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
    pub message: u64,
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
    pub remote: Room,
    pub loader: crate::media::Loader,
    cursor: Option<Value>,
    serial: u64,
    inline_bytes: usize,
    changed: bool,
    confirm: Option<(bool, u64, usize, String)>,
    seen_remote: HashSet<String>,
    pub notice: Option<String>,
    pub pending_batch_save: Option<(usize, i64)>,
    /// 图库远端请求的关联号序列。
    pub request_seq: u64,
    /// 当前在途的远端相册请求；回执必须同时匹配请求号、账号、房间与连接代际。
    pub pending: Option<RemoteRequest>,
}

pub struct RemoteRequest {
    pub request_id: u64,
    pub account: usize,
    pub local_room_id: i64,
    pub remote_room: i64,
    pub generation: u64,
}

impl Gallery {
    fn clear_remote(&mut self) {
        self.loader = Default::default();
        self.remote.messages.clear();
        self.remote_offset = 0;
        self.cursor = None;
        self.inline_bytes = 0;
        self.seen_remote.clear();
        self.notice = None;
        self.pending = None;
        self.pending_batch_save = None;
        self.confirm = None;
        self.remote_loading = false;
        self.remote_has_more = true;
        self.changed = true;
    }

    pub fn reset(&mut self, account: usize, _removed: bool) {
        if self.owner.is_some_and(|(acc, _, _)| acc == account) {
            self.clear_remote();
            self.owner = None;
            self.open = false;
            self.opening = false;
        }
    }

    pub fn discard(&mut self, account: usize, room: Option<i64>, id: &str) {
        if self
            .owner
            .is_some_and(|(a, _, r)| a == account && room.is_none_or(|target| target == r))
        {
            self.seen_remote.remove(id);
            if let Some(index) = self.remote.messages.iter().position(|m| m.remote_id == id) {
                self.inline_bytes = self
                    .inline_bytes
                    .saturating_sub(inline_size(&self.remote.messages.remove(index)));
                self.changed = true;
            }
        }
    }

    pub fn renew(&mut self, renewal: &crate::bridge::patch::Renewal) {
        let Some(files) = &renewal.patch.files else {
            return;
        };
        if self
            .owner
            .is_none_or(|(a, _, r)| a != renewal.account || Some(r) != renewal.room_id)
        {
            return;
        }
        let Some(message) = self
            .remote
            .messages
            .iter_mut()
            .find(|m| m.remote_id == renewal.message_id)
        else {
            return;
        };
        self.inline_bytes = self.inline_bytes.saturating_sub(inline_size(message));
        message.images = gallery_images(files, &mut self.inline_bytes);
        self.changed = true;
        if message.images.is_empty() {
            self.discard(renewal.account, renewal.room_id, &renewal.message_id);
        }
    }
}

fn inline_size(message: &Message) -> usize {
    message
        .images
        .iter()
        .filter(|pic| pic.remote.is_none())
        .filter_map(|pic| pic.bytes.as_ref())
        .map(|bytes| bytes.len())
        .sum()
}

fn gallery_images(
    files: &[crate::ica::types::files::MessageFile],
    used: &mut usize,
) -> Vec<Picture> {
    let mut remaining = MAX_TOTAL_BYTES.saturating_sub(*used);
    let images = files
        .iter()
        .filter(|file| file.is_image())
        .take(MAX_IMAGES)
        .map(|file| crate::bridge::messages::file_picture(file, &mut remaining))
        .collect();
    *used = MAX_TOTAL_BYTES - remaining;
    images
}

/// 图库有独立的消息命名空间和限额，不把远端历史混进聊天、未读数或检索结果。
pub fn update(chat: &mut Chat, app: &mut AppControl<'_>) {
    let gallery = &mut chat.gallery;
    if let Some((account, local, remote)) = gallery.owner
        && chat
            .bridge
            .as_ref()
            .is_some_and(|bridge| !bridge.owns_room(account, local, remote))
    {
        gallery.reset(account, true);
    }
    let changed = gallery
        .loader
        .poll(std::slice::from_mut(&mut gallery.remote))
        | std::mem::take(&mut gallery.changed);
    if changed {
        chat.viewer.sync(app, |source| {
            (source == crate::media::viewer::Source::Gallery)
                .then_some(std::slice::from_ref(&gallery.remote))
        });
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
        chat.gallery.clear_remote();
        chat.gallery.remote = Room {
            account: room.account,
            id: room.id,
            remote_id: room.remote_id,
            ..Default::default()
        };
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

pub fn collect_entries(room: &Room, remote_entries: &[Message]) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut seen_remote_ids = HashSet::new();

    for (msg, loaded) in room
        .messages
        .iter()
        .rev()
        .map(|m| (m, true))
        .chain(remote_entries.iter().map(|m| (m, false)))
    {
        // 本地撤回或隐藏的记录同样覆盖远端旧副本。
        if !msg.remote_id.is_empty() && !seen_remote_ids.insert(&msg.remote_id) {
            continue;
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
                message: msg.id,
                remote_msg_id: msg.remote_id.clone(),
                slot: Some(slot),
                kind,
                month: month.clone(),
                time_label: t.clone(),
                timestamp_ms: msg.timestamp_ms,
                author: msg.author.clone(),
                name: format!("图片 #{}", slot + 1),
                picture: Some(pic.clone()),
                from_loaded: loaded,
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
                    message: msg.id,
                    remote_msg_id: msg.remote_id.clone(),
                    slot: None,
                    kind,
                    month: month.clone(),
                    time_label: t.clone(),
                    timestamp_ms: msg.timestamp_ms,
                    author: msg.author.clone(),
                    name,
                    picture: None,
                    from_loaded: loaded,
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
                message: msg.id,
                remote_msg_id: msg.remote_id.clone(),
                slot: None,
                kind,
                month: month.clone(),
                time_label: t.clone(),
                timestamp_ms: msg.timestamp_ms,
                author: msg.author.clone(),
                name: file.clone(),
                picture: None,
                from_loaded: loaded,
            });
        }
    }

    entries.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp_ms));
    entries
}

pub fn request_more(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    if chat.bridge.is_none()
        || chat.gallery.remote_loading
        || !chat.gallery.remote_has_more
        || chat.gallery.owner != Some((room.account, room.id, room.remote_id))
    {
        return;
    }
    let remote_id = room.remote_id;
    let local_room_id = room.id;
    let account = room.account;
    let page = chat
        .gallery
        .cursor
        .clone()
        .unwrap_or_else(|| json!(chat.gallery.remote_offset));
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    let request_id = {
        let seq = &mut chat.gallery.request_seq;
        *seq = seq.wrapping_add(1).max(1);
        *seq
    };
    let ok = chat
        .dispatch(index, |room_id| IcaCommand::SocketApiCallTracked {
            event: "fetchImageMessages".into(),
            args: vec![json!(room_id), page, Value::Null],
            expect_ack: true,
            request_id,
        })
        .is_ok();
    if !ok {
        chat.gallery.remote_loading = false;
        chat.gallery.pending = None;
        chat.gallery.notice = Some("无法请求服务端相册，请检查 Bridge 连接".into());
        return;
    }
    chat.gallery.remote_loading = true;
    chat.gallery.notice = None;
    chat.gallery.pending = Some(RemoteRequest {
        request_id,
        account,
        local_room_id,
        remote_room: remote_id,
        generation,
    });
}

fn pending_matches(chat: &Chat, data: &Value, account: usize) -> bool {
    let Some(pending) = &chat.gallery.pending else {
        return false;
    };
    if pending.account != account
        || chat.gallery.owner != Some((pending.account, pending.local_room_id, pending.remote_room))
    {
        return false;
    }
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    if generation != pending.generation {
        return false;
    }
    // Tracked 在客户端为新旧桥统一补请求号。
    data["requestId"].as_u64() == Some(pending.request_id)
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let Some((owner_acc, _, owner_remote)) = chat.gallery.owner else {
        return;
    };
    let account = event
        .bridge_key
        .parse::<usize>()
        .ok()
        .or_else(|| (chat.account_uid(owner_acc) == Some(uin)).then_some(owner_acc));
    if account != Some(owner_acc) || chat.account_uid(owner_acc) != Some(uin) {
        return;
    }
    let name = event.name();
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    match name {
        "socketApiResponse" if data["event"].as_str() == Some("fetchImageMessages") => {
            if !chat.gallery.remote_loading || !pending_matches(chat, data, owner_acc) {
                return;
            }
            chat.gallery.pending = None;
            chat.gallery.remote_loading = false;
            let raw_list = data["ack"].as_array().and_then(|arr| {
                if arr.len() == 1 && arr[0].is_array() {
                    arr[0].as_array()
                } else {
                    Some(arr)
                }
            });
            let Some(items) = raw_list else {
                chat.gallery.notice = Some("相册回包无效，请重试".into());
                return;
            };
            apply_page(chat, owner_acc, owner_remote, items);
        }
        "commandFailed"
            if data["kind"].as_str() == Some("socketApiCall")
                && data["event"].as_str() == Some("fetchImageMessages") =>
        {
            if !pending_matches(chat, data, owner_acc) {
                return;
            }
            chat.gallery.pending = None;
            chat.gallery.remote_loading = false;
            chat.gallery.notice = Some("拉取服务端相册失败，请稍后重试".into());
        }
        _ => {}
    }
}

/// 按原始页长推进；尾行缺少有效游标或游标未前进时回退 offset。
fn apply_page(chat: &mut Chat, account: usize, room: i64, items: &[Value]) {
    let Some(bridge) = chat.bridge.as_ref() else {
        return;
    };
    let gallery = &mut chat.gallery;
    if items.is_empty() {
        gallery.remote_has_more = false;
        gallery.notice = Some("没有更多远端图片记录".into());
        return;
    }
    for item in items {
        if item
            .get("roomId")
            .is_some_and(|id| id.as_i64().or_else(|| id.as_str()?.parse().ok()) != Some(room))
        {
            continue;
        }
        let Ok(wire) = WireMessage::deserialize(item) else {
            continue;
        };
        if wire.msg_id.is_empty() {
            continue;
        }
        if crate::model::Visibility::from_wire(&wire)
            .redaction()
            .is_some()
            || wire.system
            || bridge.redacted(account, room, &wire.msg_id)
            || !gallery.seen_remote.insert(wire.msg_id.clone())
        {
            continue;
        }
        let images = gallery_images(&wire.files, &mut gallery.inline_bytes);
        if images.is_empty() {
            gallery.seen_remote.remove(&wire.msg_id);
            continue;
        }
        gallery.serial += 1;
        gallery.remote.messages.push(Message {
            id: gallery.serial,
            remote_id: wire.msg_id,
            timestamp_ms: wire.time.timestamp_millis(),
            time: wire.time_text,
            author: wire.sender_name,
            images,
            ..Default::default()
        });
    }
    gallery.remote_offset = gallery.remote_offset.saturating_add(items.len());
    let next = items.last().filter(|item|{
        bridge.capabilities(account).history_cursor
            && item["time"].as_i64().is_some_and(|t| t!=0)
            && crate::ica::types::message::message_id(&item["_id"]).is_some()
            && item.get("roomId").is_none_or(|rid|rid.as_i64()==Some(room))
    }).map(|item| {
        json!({"id":item["_id"],"time":item["time"],"roomId":room,"offset":gallery.remote_offset})
    });
    gallery.cursor = next.filter(|page| {
        gallery
            .cursor
            .as_ref()
            .is_none_or(|old| old["id"] != page["id"] || old["time"] != page["time"])
    });
    gallery.remote_has_more = true;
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
