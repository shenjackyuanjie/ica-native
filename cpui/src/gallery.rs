//! 会话相册：按当前会话汇总图片、动图、视频与文件，提供分类、月份筛选与原文定位跳转。

#[cfg(test)]
#[path = "gallery/tests/mod.rs"]
mod tests;

use std::collections::{BTreeSet, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use chrono::{DateTime, Local};
use cpui::{AppControl, FileDialog, FileDialogOutcome, IconName, Shortcut, Ui};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ica::{BridgeEvent, IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Picture, Room};
use crate::viewer::Origin;
use crate::windows;

const DIALOG: &str = "ica-room-gallery";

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
    fn label(self) -> &'static str {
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
    fn matches(&self, category: Category, month: Option<&str>) -> bool {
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
    open: bool,
    opening: bool,
    owner: Option<(usize, i64, i64)>,
    category: Category,
    month: Option<String>,
    remote_loading: bool,
    remote_has_more: bool,
    remote_offset: usize,
    remote_entries: Vec<Entry>,
    seen_remote: HashSet<String>,
    notice: Option<String>,
    pending_batch_save: Option<(usize, i64)>,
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
    DateTime::from_timestamp_millis(ts_ms)
        .map(|dt| dt.with_timezone(&Local).format("%Y年%m月").to_string())
        .unwrap_or_else(|| "未知月份".into())
}

fn time_text(ts_ms: i64, fallback: &str) -> String {
    if ts_ms <= 0 {
        return fallback.to_owned();
    }
    DateTime::from_timestamp_millis(ts_ms)
        .map(|dt| dt.with_timezone(&Local).format("%m/%d %H:%M").to_string())
        .unwrap_or_else(|| fallback.to_owned())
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

fn save_gallery_images(folder: &Path, entries: &[Entry]) -> Result<usize, &'static str> {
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
            .and_then(|_| file.sync_all())
            .map_err(|_| "保存图片时写入失败")?;
        saved += 1;
    }
    Ok(saved)
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(index) = windows::index(chat, ui.window()) else {
        return;
    };
    if ui.shortcut_pressed(Shortcut::command('g').shift()) {
        open(chat, index);
    }
    let key = (
        chat.rooms[index].account,
        chat.rooms[index].id,
        chat.rooms[index].remote_id,
    );
    if chat.gallery.open && chat.gallery.owner != Some(key) {
        return;
    }
    if std::mem::take(&mut chat.gallery.opening) {
        ui.open_dialog(DIALOG);
    }
    if !chat.gallery.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    }

    if let Some((acc, rid)) = chat.gallery.pending_batch_save
        && (acc, rid) == (chat.rooms[index].account, chat.rooms[index].id)
    {
        match ui.file_dialog_outcome(("gallery-batch-save", rid)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.gallery.pending_batch_save = None;
                if let Some(folder) = paths.first() {
                    let all = collect_entries(&chat.rooms[index], &chat.gallery.remote_entries);
                    let cat = chat.gallery.category;
                    let month_filter = chat.gallery.month.as_deref();
                    let filtered: Vec<Entry> = all
                        .into_iter()
                        .filter(|e| e.matches(cat, month_filter))
                        .collect();
                    match save_gallery_images(folder, &filtered) {
                        Ok(0) => {
                            ui.toast("没有可保存的原图，请先点开大图加载").warning();
                        }
                        Ok(n) => {
                            ui.toast(format!("已批量保存 {n} 张图片")).success();
                        }
                        Err(e) => {
                            ui.toast(e).warning();
                        }
                    }
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.gallery.pending_batch_save = None;
            }
            Some(_) | None => {}
        }
    }

    let entries = collect_entries(&chat.rooms[index], &chat.gallery.remote_entries);
    let mut months = BTreeSet::new();
    for e in &entries {
        months.insert(e.month.clone());
    }
    let month_list: Vec<String> = months.into_iter().rev().collect();
    if let Some(m) = &chat.gallery.month
        && !month_list.contains(m)
    {
        chat.gallery.month = None;
    }

    let cat = chat.gallery.category;
    let month_filter = chat.gallery.month.clone();
    let visible: Vec<Entry> = entries
        .into_iter()
        .filter(|e| e.matches(cat, month_filter.as_deref()))
        .collect();

    let mut close = false;
    let mut fetch_more = false;
    let mut jump_local: Option<u64> = None;
    let mut jump_remote: Option<String> = None;
    let mut open_viewer = None;
    let mut load_pic: Option<(u64, usize)> = None;
    let mut trigger_batch_save = false;

    let room_name = chat.rooms[index].name.clone();
    let room_id = chat.rooms[index].id;
    let room_account = chat.rooms[index].account;
    let online = chat.bridge.is_some();
    let height = (ui.window_size().1 - 140.0).clamp(320.0, 600.0);
    let t = ui.theme();

    ui.dialog(DIALOG)
        .title(format!("会话相册 · {room_name}"))
        .children(|ui| {
            ui.column().w_fill().h(height).gap(10).children(|ui| {
                let categories = [
                    (Category::All, "全部"),
                    (Category::Image, "图片"),
                    (Category::Sticker, "表情"),
                    (Category::Animated, "动图"),
                    (Category::Video, "视频"),
                    (Category::File, "文件"),
                ];
                if ui.available_width() < 24.0 * ui.theme().font_size {
                    ui.select(&mut chat.gallery.category, &categories)
                        .w_fill()
                        .aria_label("媒体分类");
                } else {
                    ui.segmented(&mut chat.gallery.category)
                        .w_fill()
                        .aria_label("媒体分类")
                        .children(|g| {
                            for (cat, label) in categories {
                                g.item(cat, label);
                            }
                        });
                }
                ui.flow().w_fill().gap(8).items_center().children(|ui| {
                    if ui.button("批量保存已加载原图").outline().small().clicked() {
                        trigger_batch_save = true;
                    }
                    if online
                        && ui
                            .button("拉取更多图片")
                            .outline()
                            .small()
                            .disabled(chat.gallery.remote_loading)
                            .clicked()
                    {
                        fetch_more = true;
                    }
                    if ui.button("关闭").ghost().small().clicked() {
                        close = true;
                    }
                });

                if !month_list.is_empty() {
                    ui.flow().w_fill().gap(6).items_center().children(|ui| {
                        if ui
                            .button("全部月份")
                            .small()
                            .when(chat.gallery.month.is_none(), |b| b.primary())
                            .clicked()
                        {
                            chat.gallery.month = None;
                        }
                        for m in &month_list {
                            let active = chat.gallery.month.as_deref() == Some(m.as_str());
                            if ui.button(m).small().when(active, |b| b.primary()).clicked() {
                                chat.gallery.month = Some(m.clone());
                            }
                        }
                    });
                }

                if let Some(notice) = &chat.gallery.notice {
                    ui.text(notice).text_sm().muted();
                }

                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.text(format!("共 {} 项", visible.len()))
                        .text_sm()
                        .muted();
                    if chat.gallery.remote_loading {
                        ui.spinner();
                        ui.text("正在加载服务端图片记录…").text_sm().muted();
                    }
                });

                if visible.is_empty() {
                    ui.column().w_fill().py(32).center().gap(8).children(|ui| {
                        ui.icon(IconName::Image)
                            .size(28)
                            .text_color(t.muted_foreground);
                        ui.text("当前筛选下暂无媒体记录").muted();
                    });
                    return;
                }
                // 相册沿用聊天缓存；只解码可见行，避免长列表在每帧循环挤掉前面的图片。
                ui.list(visible.len())
                    .estimated_row_height(88)
                    .fill()
                    .row_key(|i| {
                        let e = &visible[i];
                        (e.local_msg_id, &e.remote_msg_id, e.slot, i)
                    })
                    .show(|ui, idx| {
                        let entry = &visible[idx];
                        ui.column().w_fill().gap(8).pb(8).children(|ui| {
                            if idx == 0 || visible[idx - 1].month != entry.month {
                                ui.text(&entry.month).font_semibold().text_sm();
                            }
                            ui.row()
                                .w_fill()
                                .p(8)
                                .gap(10)
                                .rounded(8)
                                .bg(t.muted)
                                .items_center()
                                .children(|ui| {
                                    if let Some(pic) = &entry.picture {
                                        if let Some(bytes) = pic.display_bytes() {
                                            if let Some(bitmap) = chat.thumbnails.get(bytes) {
                                                let (bw, bh) = bitmap.size();
                                                let scale =
                                                    (64.0 / bw.max(bh).max(1) as f32).min(1.0);
                                                ui.image(&bitmap)
                                                    .size(
                                                        (bw as f32 * scale).max(24.0),
                                                        (bh as f32 * scale).max(24.0),
                                                    )
                                                    .alt(&entry.name);
                                            } else {
                                                ui.icon(IconName::Image).size(28);
                                            }
                                        } else {
                                            ui.icon(IconName::Image)
                                                .size(28)
                                                .text_color(t.muted_foreground);
                                        }
                                    } else {
                                        ui.icon(IconName::File).size(28).text_color(t.accent);
                                    }
                                    ui.column().w_fill().gap(2).children(|ui| {
                                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                                            ui.text(format!(
                                                "[{}] {}",
                                                if entry.picture.as_ref().is_some_and(|p| p.sticker)
                                                {
                                                    "表情"
                                                } else {
                                                    entry.kind.label()
                                                },
                                                entry.name
                                            ))
                                            .font_medium()
                                            .truncate();
                                            ui.spacer();
                                            ui.text(&entry.time_label).text_sm().muted();
                                        });
                                        let author_line = if entry.from_loaded {
                                            entry.author.clone()
                                        } else {
                                            format!("{} · 远端历史", entry.author)
                                        };
                                        ui.text(author_line).text_sm().muted();
                                    });
                                    if let (Some(pic), Some(msg_id), Some(slot)) =
                                        (&entry.picture, entry.local_msg_id, entry.slot)
                                    {
                                        if pic.display_bytes().is_some() {
                                            if ui.button("查看大图").outline().small().clicked()
                                                && let Some(msg) = chat.rooms[index]
                                                    .messages
                                                    .iter()
                                                    .find(|m| m.id == msg_id)
                                            {
                                                open_viewer = Some((msg, slot));
                                            }
                                        } else if pic.remote.is_some()
                                            && online
                                            && ui
                                                .button(if pic.loading {
                                                    "加载中…"
                                                } else {
                                                    "加载图片"
                                                })
                                                .outline()
                                                .small()
                                                .disabled(pic.loading)
                                                .clicked()
                                        {
                                            load_pic = Some((msg_id, slot));
                                        }
                                    }
                                    if ui.button("定位原文").primary().small().clicked() {
                                        if let Some(id) = entry.local_msg_id {
                                            jump_local = Some(id);
                                        } else if !entry.remote_msg_id.is_empty() {
                                            jump_remote = Some(entry.remote_msg_id.clone());
                                        }
                                    }
                                });
                        });
                    });
            });
        });

    if let Some((msg, slot)) = open_viewer {
        chat.viewer.open(
            ui,
            Origin {
                account: room_account,
                room: room_id,
                message: msg.id,
            },
            msg,
            slot,
            visible
                .iter()
                .filter_map(|e| Some((e.local_msg_id?, e.slot?, e.picture.as_ref()?))),
        );
    }
    if let Some((msg_id, slot)) = load_pic {
        chat.load_picture(index, msg_id, slot);
    }
    if trigger_batch_save {
        chat.gallery.pending_batch_save = Some((room_account, room_id));
        ui.show_file_dialog(
            ("gallery-batch-save", room_id),
            FileDialog::open_folder().title("选择保存图片的文件夹"),
        );
    }
    if fetch_more {
        request_more(chat, index);
    }
    if let Some(id) = jump_local {
        chat.history.jump_to_message(room_id, id);
        close = true;
    } else if let Some(remote_id) = jump_remote {
        crate::lookup::jump_remote(chat, index, remote_id);
        close = true;
    }
    if close || !ui.is_dialog_open(DIALOG) {
        chat.gallery.open = false;
        ui.close_dialog(DIALOG);
    }
}
