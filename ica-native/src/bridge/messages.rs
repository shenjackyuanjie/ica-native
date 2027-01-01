//! 协议消息与视图消息之间的单向转换。保留原始字符串 ID 做分页、去重、引用。

#[cfg(test)]
#[path = "tests/messages.rs"]
mod tests;

use crate::ica::IcaCommand;
use crate::ica::types::files::MessageFile;
use crate::ica::types::message::{
    At, LastMessage, MAX_IMAGE_PAYLOAD_BYTES, Message as WireMessage, RecallInfo, ReplyMessage,
    SEND_BODY_TOO_LARGE, SendMessage,
};
use crate::media::Remote;
use crate::model::{
    ACCENT_OTHER, ACCENT_SELF, MAX_IMAGE_BYTES, MAX_INLINE_IMAGE_BYTES, MAX_NON_IMAGE_FILES,
    Message, Picture, QUOTE_ATTACHMENT_PLACEHOLDER, Reaction, Redaction, Room, Visibility,
};
use crate::preferences::{self, ImageQuality};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Default)]
struct Marker {
    pending: Option<bool>,
    flags: Visibility,
    recall: Option<RecallInfo>,
}

impl Marker {
    fn visible_flags(&self) -> Visibility {
        let mut flags = self.flags;
        if let Some(show) = self.pending {
            flags.hide |= !show;
            flags.reveal = show;
        }
        flags
    }
}

#[derive(Default)]
pub struct Redactions {
    pub changed: HashSet<(Option<i64>, String)>,
    // 彻底删除不同于可恢复的隐藏：旧页、定位和图库都不得再展示。
    removed: HashMap<Option<i64>, HashSet<String>>,
    // 老协议单发消息 ID；携带房间号的载荷必须严格限定在原房间。
    account: HashMap<String, Marker>,
    rooms: HashMap<i64, HashMap<String, Marker>>,
}

impl Redactions {
    pub fn remember(&mut self, room: Option<i64>, id: &str, reason: Redaction) {
        self.remember_recall(room, id, reason, None);
    }

    pub fn remember_recall(
        &mut self,
        room: Option<i64>,
        id: &str,
        reason: Redaction,
        recall: Option<RecallInfo>,
    ) {
        let flags = Visibility {
            deleted: reason == Redaction::Recalled,
            hide: reason == Redaction::Hidden,
            flash: reason == Redaction::Flash,
            reveal: false,
        };
        self.update(room, id, flags, Some(false), recall);
    }

    fn entry(&self, room: i64, id: &str) -> Option<&Marker> {
        self.rooms
            .get(&room)
            .and_then(|r| r.get(id))
            .or_else(|| self.account.get(id))
    }

    pub fn reason(&self, room: i64, id: &str) -> Option<Redaction> {
        if self.removed(room, id) {
            return Some(Redaction::Removed);
        }
        self.entry(room, id)?.visible_flags().redaction()
    }

    /// 只覆盖显示投影，仍接收真实的撤回/闪照；回滚不写旧的协议事实。
    pub fn stage(&mut self, room: i64, id: &str, reveal: bool) {
        let marker = self
            .rooms
            .entry(room)
            .or_default()
            .entry(id.to_owned())
            .or_insert_with(|| self.account.get(id).cloned().unwrap_or_default());
        marker.pending = Some(reveal);
        self.changed.insert((Some(room), id.to_owned()));
    }

    pub fn finish(&mut self, room: i64, id: &str, commit: bool) -> Option<bool> {
        let marker = self.rooms.get_mut(&room)?.get_mut(id)?;
        let reveal = marker.pending.take()?;
        if commit {
            marker.flags.hide |= !reveal;
            marker.flags.reveal = reveal;
        }
        self.changed.insert((Some(room), id.to_owned()));
        Some(reveal)
    }

    /// 恢复撤回占位：撤销本地显示决定，但保留服务端的 deleted 事实，不能把它升级成隐藏消息。
    pub fn restore_recalled(&mut self, room: i64, id: &str) -> bool {
        if self.entry(room, id).is_none() {
            return false;
        }
        // 新协议按房间保存标记；旧协议撤回可能只有 account 表中的账号级标记，entry() 两种
        // 作用域都能找到。恢复时把结果落到房间级覆盖项：后续同账号的账号级事件只遍历已有
        // 房间项合并，这样它们不会覆盖本次“恢复为撤回占位”的本地决定。
        let inherited = self.account.get(id).cloned();
        let marker = self
            .rooms
            .entry(room)
            .or_default()
            .entry(id.to_owned())
            .or_insert_with(|| inherited.unwrap_or_default());
        marker.pending = None;
        // restore_recalled 只撤销本地的显示选择：服务端已撤回的事实和会话内其他状态保持不变，
        // 不能遗留 hide 标志，否则占位会被解释为「消息已隐藏」。
        marker.flags.deleted = true;
        marker.flags.hide = false;
        marker.flags.reveal = false;
        self.changed.insert((Some(room), id.to_owned()));
        true
    }

    /// 未携带 reveal 的迟到正文不改变已有显隐决定；显式 false 必须覆盖先前的 true。
    pub fn update(
        &mut self,
        room: Option<i64>,
        id: &str,
        flags: Visibility,
        reveal: Option<bool>,
        recall: Option<RecallInfo>,
    ) -> bool {
        fn merge(
            entry: &mut Marker,
            flags: Visibility,
            reveal: Option<bool>,
            recall: Option<RecallInfo>,
        ) {
            if entry.pending == Some(true)
                && (reveal == Some(false)
                    || flags.flash
                    || (flags.deleted && !entry.flags.deleted)
                    || (flags.hide && !entry.flags.hide))
            {
                entry.pending = None;
            }
            entry.flags.merge(flags, reveal);
            if let Some(recall) = recall {
                let current = entry.recall.get_or_insert_default();
                current.time = recall.time.or(current.time);
                if !recall.operator.is_empty() {
                    current.operator = recall.operator;
                }
            }
        }
        if let Some(room) = room {
            if !flags.deleted
                && !flags.hide
                && !flags.flash
                && reveal != Some(true)
                && self.entry(room, id).is_none()
            {
                return false;
            }
            let entries = self.rooms.entry(room).or_default();
            let entry = entries
                .entry(id.to_owned())
                .or_insert_with(|| self.account.get(id).cloned().unwrap_or_default());
            let old_flags = entry.visible_flags();
            let old_recall = entry.recall.clone();
            merge(entry, flags, reveal, recall);
            let changed = old_flags != entry.visible_flags() || old_recall != entry.recall;
            if changed {
                self.changed.insert((Some(room), id.to_owned()));
            }
            changed
        } else {
            self.changed.insert((None, id.to_owned()));
            for entries in self.rooms.values_mut() {
                if let Some(entry) = entries.get_mut(id) {
                    merge(entry, flags, reveal, recall.clone());
                }
            }
            merge(
                self.account.entry(id.to_owned()).or_default(),
                flags,
                reveal,
                recall,
            );
            true
        }
    }

    pub fn remove(&mut self, room: Option<i64>, ids: &[String]) {
        self.removed
            .entry(room)
            .or_default()
            .extend(ids.iter().cloned());
    }

    /// 先于建房到达的撤回没有摘要 ID，只能暂时弃用第一份未核实的摘要。
    pub fn has_masked_message(&self, room: i64) -> bool {
        self.removed.contains_key(&Some(room))
            || self.rooms.get(&room).is_some_and(|entries| {
                entries
                    .values()
                    .any(|m| m.visible_flags().redaction().is_some())
            })
    }

    pub fn removed(&self, room: i64, id: &str) -> bool {
        [None, Some(room)]
            .iter()
            .any(|scope| self.removed.get(scope).is_some_and(|ids| ids.contains(id)))
    }
    pub fn record(&mut self, remote: i64, msg: &WireMessage) -> bool {
        let reveal = msg
            .wire
            .as_ref()
            .and_then(|raw| raw.get("reveal"))
            .and_then(crate::ica::types::message::protocol_bool)
            .or(msg.reveal.then_some(true));
        self.update(
            Some(remote),
            &msg.msg_id,
            Visibility::from_wire(msg),
            reveal,
            msg.recall_info.clone(),
        )
    }

    fn project(&self, room: i64, message: &mut Message, mut flags: Visibility) {
        if let Some(marker) = self.entry(room, &message.remote_id) {
            flags = marker.visible_flags();
            if marker.recall.is_some() {
                message.recall_info.clone_from(&marker.recall);
            }
        }
        // 没有正文的隐藏行要等定点回包，不能被无关事件改成可交互的空白行。
        if message.hidden && flags.redaction().is_none() && !message.has_payload() {
            return;
        }
        message.set_visibility(flags);
        // 受保护隐藏沿用定点重新获取；闪照不留可加载入口。撤回保留完整载荷供防撤回显示。
        if self.entry(room, &message.remote_id).is_none_or(|marker| {
            marker.pending != Some(false)
                || marker.flags.flash
                || marker.flags.redaction() == Some(Redaction::Hidden)
        }) && matches!(
            flags.redaction(),
            Some(Redaction::Hidden | Redaction::Flash)
        ) {
            message.original_text = None;
            clear_quote(message);
            message.images.clear();
            message.reply_files.clear();
            message.downloads.clear();
            message.forward = None;
            message.raw_msg = None;
            message.wire = None;
            message.code = None;
            message.markdown = false;
            message.button_rows.clear();
            message.reactions.clear();
            message.file = None;
        }
    }

    pub fn apply(&self, remote: i64, room: &mut Room) -> bool {
        let mut changed = false;
        for message in &mut room.messages {
            if self.entry(remote, &message.remote_id).is_some() {
                self.project(remote, message, message.visibility);
                changed = true;
            }
            if let Some(id) = &message.quote_id
                && self.reason(remote, id).is_some()
            {
                clear_quote(message);
                changed = true;
            }
        }
        if room
            .reply
            .as_ref()
            .is_some_and(|reply| self.reason(remote, &reply.remote_id).is_some())
        {
            room.reply = None;
        } else if let Some(reply) = &mut room.reply
            && let Some(id) = &reply.quote_id
            && self.reason(remote, id).is_some()
        {
            clear_quote(reply);
        }
        if changed {
            room.lookup.invalidate();
            update_subtitle(room);
        }
        changed
    }
}

fn clear_quote(message: &mut Message) {
    message.quote = None;
    message.quote_author = None;
    message.quote_id = None;
}
/// 单行摘要：超级表情显示为 `[表情名]`，其余正文照旧截取前 96 个字符。
fn preview_text(text: &str) -> String {
    let summary = crate::chat::superface::summary(text);
    crate::chat::history::face_safe_prefix(&summary, 96).to_owned()
}

fn update_subtitle(room: &mut Room) {
    room.mirror.changed();
    if let Some(last) = room.messages.last() {
        room.subtitle = message_preview(last);
    } else {
        room.subtitle = if room.group { "群聊" } else { "好友" }.into();
    }
}

fn message_preview(message: &Message) -> String {
    preview_text(&message.text)
}

/// 本地隐藏/恢复后同步会话列表摘要，保持隐藏消息的摘要遮挡。
pub fn sync_subtitle(room: &mut Room) {
    update_subtitle(room);
}

/// 受保护隐藏时正文已被清空；显式恢复后用定点拉回的原协议消息重建本地内容。
pub fn restore_from_wire(
    room: &mut Room,
    mut wire: WireMessage,
    mine: Option<i64>,
    remote: i64,
    blocked: &Redactions,
) -> bool {
    // 发出 fetchMessagesAround 后可能又收到隐藏、撤回或闪照标记。
    if blocked.reason(remote, &wire.msg_id).is_some() || wire.flash {
        return false;
    }
    wire.reveal = true;
    let Some(index) = room
        .messages
        .iter()
        .position(|message| message.remote_id == wire.msg_id)
    else {
        return false;
    };
    let id = room.messages[index].id;
    let mut restored = convert(wire, mine, id, remote, blocked);
    restored.content_version = room.messages[index].content_version.wrapping_add(1);
    room.messages[index] = restored;
    prune_snapshot(room);
    revised(room, index);
    true
}

/// 摘要正文的宽松上限：只挡大段重复，给 <IcaAt qq=…>名字</IcaAt> 这类标记留足空间。
const SUMMARY_CHARS: usize = 512;

/// 旧版 OICQ 的私聊 / 群聊消息 ID（与 history::latest_history_message_id 同形）。
/// 只用于缩小无 ID 列表摘要的失效范围，不改变正式消息撤回的账号范围。
pub fn legacy_room(id: &str) -> Option<i64> {
    if !matches!(id.len(), 24 | 28) {
        return None;
    }
    let bytes = STANDARD.decode(id).ok()?;
    let room = i64::from(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?));
    match bytes.len() {
        17 if room > 0 => Some(room),
        21 if room > 0 => Some(-room),
        _ => None,
    }
}

/// 截断时不留下半截标记，避免预览层把残缺的 `<IcaAt>` 当成正文显示。
fn clip(text: &str) -> String {
    if text.chars().nth(SUMMARY_CHARS).is_none() {
        return text.to_owned();
    }
    let kept = crate::chat::history::face_safe_prefix(text, SUMMARY_CHARS);
    match kept.rfind('<') {
        Some(at) if !kept[at..].contains('>') => kept[..at].to_owned(),
        _ => kept.to_owned(),
    }
}

/// 列表摘要只服务冷启动预览：lastMessage 没有消息 ID，不能当成已校验历史写进 messages。
pub fn summary(last: &LastMessage, utime: i64, mine: Option<i64>) -> Option<Box<Message>> {
    let text = clip(last.content.as_deref().unwrap_or_default().trim());
    if text.is_empty() {
        return None;
    }
    let timestamp_ms = utime.max(0);
    // 时间文本优先用协议给的展示时间；缺失时才按有效的活跃时间补一个本地时刻。
    let time = match last.timestamp.as_deref().map(str::trim) {
        Some(stamp) if !stamp.is_empty() => stamp.chars().take(5).collect(),
        _ if timestamp_ms > 0 => Local
            .timestamp_millis_opt(timestamp_ms)
            .single()
            .map_or_else(String::new, |at| at.format("%H:%M").to_string()),
        _ => String::new(),
    };
    let sender_id = last.user_id.unwrap_or_default();
    let author = last
        .username
        .as_deref()
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect::<String>();
    Some(Box::new(Message {
        timestamp_ms,
        sender_id,
        avatar: author.chars().take(1).collect(),
        mine: mine.is_some_and(|uid| uid != 0 && uid == sender_id),
        author,
        time,
        text,
        ..Default::default()
    }))
}

/// 历史或推送追上摘要后就不再保留它，避免旧摘要长期驻留再把撤回前的原文带回来。
fn prune_snapshot(room: &mut Room) {
    let reached = room.snapshot.as_deref().is_some_and(|snapshot| {
        room.messages
            .last()
            .is_some_and(|last| last.timestamp_ms >= snapshot.timestamp_ms)
    });
    if reached {
        room.snapshot = None;
    }
    if room.snapshot.is_none() && !room.messages.is_empty() {
        room.mirror.drop_summary();
    }
}

pub fn reply_payload(message: &Message) -> ReplyMessage {
    ReplyMessage {
        msg_id: message.remote_id.clone(),
        content: message.text.clone(),
        sender_name: message
            .reply_author
            .as_ref()
            .unwrap_or(&message.author)
            .clone(),
        file: message.reply_files.last().cloned(),
        files: message.reply_files.clone(),
    }
}

pub fn command(room: &Room, remote: i64, message: &Message) -> Result<IcaCommand, &'static str> {
    let reply_to = if let Some(reply) = &room.reply {
        let original = room
            .messages
            .iter()
            .find(|m| !m.system && m.id == reply.id && m.remote_id == reply.remote_id)
            .ok_or("引用已失效，请重新选择")?;
        Some(reply_payload(original))
    } else {
        None
    };
    command_with_reply(room, remote, message, reply_to)
}

/// 构造指定回复的发送命令，不读取输入框当前的引用。
pub fn command_with_reply(
    room: &Room,
    remote: i64,
    message: &Message,
    reply_to: Option<ReplyMessage>,
) -> Result<IcaCommand, &'static str> {
    let content = message.text.clone();
    let mentions: Vec<_> = message
        .mentions
        .iter()
        .filter(|m| room.group && m.user_id > 0 && !m.text.is_empty() && content.contains(&m.text))
        .cloned()
        .collect();
    if let Some(pending) = &message.pending_file {
        let file = crate::media::transfers::storage::open_source(&pending.path, pending.size)?;
        return Ok(IcaCommand::SendFileMessage {
            room_id: remote,
            content,
            reply_to,
            mentions,
            file_name: pending.name.clone(),
            file_type: pending.file_type.clone(),
            file,
            file_size: pending.size,
        });
    }
    if message.file.is_some() {
        return Err("连接模式请重新选择本地文件");
    }
    if message.images.is_empty() {
        if content.trim().is_empty() {
            return Err("请输入消息");
        }
        // 只有表情面板显式选中的超级表情才让 Bridge 还原成表情元素。
        // 手打的同形文本一旦整串匹配就会被 Bridge 改写，这里改走 raw 链按字面发送；
        // 引用关系仍由 raw 链里的 reply 元素保留，不因避开改写而丢失。
        if crate::chat::superface::parse(&content).is_some() && !message.super_face {
            let mut chain = Vec::with_capacity(2);
            if let Some(reply) = &reply_to {
                chain.push(json!({"type": "reply", "data": {"id": reply.msg_id}}));
            }
            chain.push(json!({"type": "text", "data": {"text": content}}));
            return Ok(IcaCommand::SendRawMessage {
                room_id: remote,
                content: Value::Array(chain),
            });
        }
        let mut outgoing = SendMessage::new(content, remote, reply_to);
        outgoing.set_mentions(&mentions);
        return Ok(IcaCommand::SendMessage(outgoing));
    }

    // 表情通道只对单图有效：贴图库发出的那张图带着 sticker 标记，多图永远按普通图片发。
    let as_sticker = message.images.len() == 1 && message.images[0].sticker;
    // 全部校验通过才构造一个发送命令；绝不把失败的图文退化成纯文本或拆单。
    let quality = preferences::image_quality();
    let mut total = 0;
    let mut images = Vec::with_capacity(message.images.len());
    for picture in &message.images {
        let bytes = picture
            .bytes
            .as_ref()
            .filter(|_| picture.remote.is_none())
            .ok_or("请先添加本地图片")?;
        let format = image::guess_format(bytes).map_err(|_| "无法识别图片格式")?;
        if !matches!(
            format,
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::Gif
                | image::ImageFormat::WebP
        ) {
            return Err("不支持的图片格式");
        }
        // 原图、表情、GIF/WebP（可能是动图）一律原样发送，重编码只会丢帧。
        let keep = quality == ImageQuality::Original
            || picture.sticker
            || picture.gif
            || !matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg);
        let (image_type, data) = if keep {
            (format.to_mime_type().to_owned(), bytes.clone())
        } else {
            let (image_type, encoded) = send_copy(bytes, format, quality)?;
            (image_type, std::sync::Arc::from(encoded))
        };
        // 避免继续压缩、积攒已经不可能装进请求体的副本。
        if data.len() > MAX_IMAGE_PAYLOAD_BYTES - total {
            return Err(SEND_BODY_TOO_LARGE);
        }
        total += data.len();
        images.push((image_type, data));
    }
    // 绘制和发送采用相同的整条回退规则；Bridge 接收原始 UTF-16 偏移，而非绘制用字节位置。
    let orders = if crate::chat::history::image_positions(message).is_some() {
        message
            .reply_files
            .iter()
            .map(|file| file.order)
            .collect::<Option<Vec<_>>>()
    } else {
        None
    };
    // 只有入队成功才会清稿。在这里用实际发送副本校验，不在界面线程生成 Base64。
    let mut envelope = SendMessage::new(content, remote, reply_to);
    envelope.set_mentions(&mentions);
    envelope.sticker = as_sticker;
    envelope.check_image_body(&images, orders.as_deref())?;
    let SendMessage {
        content, reply_to, ..
    } = envelope;
    if images.len() == 1 {
        let (image_type, image_data) = images.remove(0);
        Ok(IcaCommand::SendImageMessage {
            room_id: remote,
            content,
            reply_to,
            mentions,
            image_type,
            image_data,
            order: orders.as_ref().and_then(|orders| orders.first().copied()),
            as_sticker,
        })
    } else {
        Ok(IcaCommand::SendMultiImageMessage {
            room_id: remote,
            content,
            reply_to,
            mentions,
            images,
            orders,
        })
    }
}

/// 发送副本的长边上限：标准 1280、高质量 2048；原图档不缩放。
const STANDARD_EDGE: u32 = 1280;
const HIGH_EDGE: u32 = 2048;
/// JPEG 质量：标准 82 在聊天尺寸下看不出损失，高质量 90 多留细节；
/// 两档都比源图小得多，且不改变已接收图片与本地原件。
const STANDARD_JPEG: u8 = 82;
const HIGH_JPEG: u8 = 90;

/// 把一张本地 PNG/JPEG 压成发送副本：先按长边缩放，再编码。
///
/// 带透明通道的 PNG 优先保持 PNG（聊天截图常见）；压不进单张上限时压白底 JPEG，
/// 仍超限就交给调用方报错，不硬塞。
pub fn send_copy(
    bytes: &[u8],
    format: image::ImageFormat,
    quality: ImageQuality,
) -> Result<(String, Vec<u8>), &'static str> {
    let (edge, jpeg_quality) = if quality == ImageQuality::Standard {
        (STANDARD_EDGE, STANDARD_JPEG)
    } else {
        (HIGH_EDGE, HIGH_JPEG)
    };
    let image =
        crate::media::viewer::decode_for_compression(bytes).map_err(|error| match error {
            crate::media::viewer::DecodeFailure::Budget => "图片超出压缩解码预算，请改用原图发送",
            _ => "图片损坏，无法压缩",
        })?;
    let image = if image.width().max(image.height()) > edge {
        image.resize(edge, edge, image::imageops::FilterType::Lanczos3)
    } else {
        image
    };
    let mut out = Vec::new();
    if format == image::ImageFormat::Png && image.color().has_alpha() {
        image
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .map_err(|_| "图片压缩失败")?;
        if out.len() <= MAX_IMAGE_PAYLOAD_BYTES {
            return Ok(("image/png".to_owned(), out));
        }
        out.clear();
        // 透明图放不进单张上限：压白底 JPEG，聊天气泡里几乎看不出差异。
        let mut flattened = image.to_rgba8();
        for pixel in flattened.pixels_mut() {
            let alpha = f32::from(pixel[3]) / 255.0;
            for channel in 0..3 {
                pixel[channel] = (f32::from(pixel[channel]) * alpha + 255.0 * (1.0 - alpha)) as u8;
            }
        }
        let rgb = image::DynamicImage::ImageRgba8(flattened).to_rgb8();
        encode_jpeg(&rgb, jpeg_quality, &mut out)?;
        return Ok(("image/jpeg".to_owned(), out));
    }
    let rgb = image.to_rgb8();
    encode_jpeg(&rgb, jpeg_quality, &mut out)?;
    Ok(("image/jpeg".to_owned(), out))
}

fn encode_jpeg(rgb: &image::RgbImage, quality: u8, out: &mut Vec<u8>) -> Result<(), &'static str> {
    image::codecs::jpeg::JpegEncoder::new_with_quality(out, quality)
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|_| "图片压缩失败")
}

fn picture(url: &str, remaining: &mut usize, limit: usize) -> Picture {
    let failed = |reason| Picture {
        error: Some(reason),
        ..Default::default()
    };
    if let Some(data) = url.strip_prefix("data:image/") {
        let Some((_, encoded)) = data.split_once(";base64,") else {
            return failed("图片编码无效");
        };
        let limit = limit.min(*remaining);
        if encoded.len() > limit.div_ceil(3) * 4 {
            return failed("图片过大");
        }
        return match STANDARD.decode(encoded) {
            Ok(bytes) if !bytes.is_empty() && bytes.len() <= limit => {
                *remaining -= bytes.len();
                Picture::local(bytes)
            }
            _ => failed("图片数据无效"),
        };
    }
    if let Some(remote) = Remote::parse(url) {
        Picture {
            remote: Some(remote),
            ..Default::default()
        }
    } else {
        warn_rejected_source(url);
        let mut picture = failed("不支持的图片来源");
        if let Some(remote) = Remote::parse_external(url) {
            picture.external = Some(remote.source_url().to_owned());
        }
        picture
    }
}

// 只记录结构，不记录用户信息、路径、查询串或解析失败的原文。
fn warn_rejected_source(raw: &str) {
    let parsed = reqwest::Url::parse(raw).ok();
    let host = parsed
        .as_ref()
        .and_then(reqwest::Url::host_str)
        .unwrap_or("未知");
    tracing::warn!(host, length = raw.len(), "不支持的图片来源");
}

pub fn parse_reactions(value: Option<&Value>) -> Vec<Reaction> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            })?;
            let count = item.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
            if id.is_empty() || count == 0 {
                return None;
            }
            let kind = item.get("type").and_then(Value::as_u64).unwrap_or(1) as u8;
            let clicked = item
                .get("is_clicked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(Reaction {
                id,
                kind,
                count,
                clicked,
            })
        })
        .collect()
}

pub fn parse_button_rows(value: Option<&Value>) -> Vec<Vec<(String, String)>> {
    let Some(rows) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let buttons = row.as_array()?;
            let list: Vec<(String, String)> = buttons
                .iter()
                .filter_map(|btn| {
                    let label = btn.get("label").and_then(Value::as_str)?.trim();
                    if label.is_empty() {
                        return None;
                    }
                    let url = btn
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    Some((label.to_owned(), url))
                })
                .collect();
            (!list.is_empty()).then_some(list)
        })
        .collect()
}

pub fn apply_extras(message: &mut Message, fields: &serde_json::Map<String, Value>) {
    if let Some(markdown) = fields.get("markdown").and_then(Value::as_bool) {
        message.markdown = markdown;
    }
    if fields.contains_key("button_rows") {
        message.button_rows = parse_button_rows(fields.get("button_rows"));
    }
    if fields.contains_key("emoji_reactions") {
        message.reactions = parse_reactions(fields.get("emoji_reactions"));
    }
}

pub fn file_picture(file: &MessageFile, remaining: &mut usize) -> Picture {
    attachment_picture(file, remaining, MAX_IMAGE_BYTES)
}

fn attachment_picture(file: &MessageFile, remaining: &mut usize, limit: usize) -> Picture {
    let mut pic = picture(&file.url, remaining, limit);
    pic.original_size = pic.bytes.as_ref().map(|b| b.len() as u64).or_else(|| {
        file.size
            .and_then(|n| u64::try_from(n).ok())
            .filter(|&n| n > 0)
    });
    pic.sticker = crate::media::visual::sticker(file);
    pic.gif = file.file_type.eq_ignore_ascii_case("image/gif")
        || file
            .name
            .as_deref()
            .is_some_and(|name| name.to_ascii_lowercase().ends_with(".gif"));
    pic
}

pub fn apply_quote(
    msg: &mut Message,
    reply: Option<ReplyMessage>,
    remote: i64,
    blocked: &Redactions,
) {
    clear_quote(msg);
    if let Some(reply) = reply
        && blocked.reason(remote, &reply.msg_id).is_none()
    {
        msg.quote_id = Some(reply.msg_id);
        let body = if reply.content.trim().is_empty()
            && (reply.file.is_some() || !reply.files.is_empty())
        {
            QUOTE_ATTACHMENT_PLACEHOLDER
        } else {
            &reply.content
        };
        msg.quote = Some(format!("{}：{}", reply.sender_name, body));
        msg.quote_author = Some(reply.sender_name);
    }
}

fn convert(
    wire: WireMessage,
    mine: Option<i64>,
    id: u64,
    remote: i64,
    blocked: &Redactions,
) -> Message {
    let mine = mine == Some(wire.sender_id);
    let flags = Visibility::from_wire(&wire);
    let recall_info = wire.recall_info.clone();
    let forward = crate::chat::forward::parse(&wire);
    let text = if let Some(card) = &forward {
        card.summary(&wire.content)
    } else {
        wire.content
    };
    let raw_msg = wire.raw_msg.as_deref().cloned();
    let code = (!wire.code.is_null()).then_some(wire.code);
    let mut msg = Message {
        id,
        remote_id: wire.msg_id,
        timestamp_ms: wire.time.timestamp_millis(),
        sender_id: wire.sender_id,
        title: wire.title,
        role: wire.role,
        author: if mine {
            "我".into()
        } else {
            wire.sender_name.clone()
        },
        reply_author: mine.then_some(wire.sender_name),
        mine,
        color: if mine { ACCENT_SELF } else { ACCENT_OTHER },
        time: if wire.time_text.trim().is_empty() {
            wire.time.with_timezone(&Local).format("%H:%M").to_string()
        } else {
            wire.time_text.chars().take(5).collect()
        },
        text,
        forward,
        raw_msg,
        code,
        recall_info,
        protocol_system: wire.system,
        ..Default::default()
    };
    msg.avatar = msg.author.chars().take(1).collect();
    apply_quote(&mut msg, wire.reply, remote, blocked);
    apply_files(&mut msg, wire.files);
    if let Some(fields) = wire.wire {
        if let Some(raw) = fields.as_object() {
            apply_extras(&mut msg, raw);
        }
        msg.wire = Some(Arc::new(*fields));
    }
    blocked.project(remote, &mut msg, flags);
    msg
}

pub fn apply_files(msg: &mut Message, attachments: Vec<MessageFile>) {
    msg.images.clear();
    msg.reply_files.clear();
    msg.downloads.clear();
    msg.file = None;
    let mut remaining = MAX_INLINE_IMAGE_BYTES;
    let mut files = Vec::new();
    let mut omitted = 0;
    for mut file in attachments {
        if file.is_image() {
            msg.images.push(attachment_picture(
                &file,
                &mut remaining,
                MAX_INLINE_IMAGE_BYTES,
            ));
        } else if files.len() < MAX_NON_IMAGE_FILES {
            msg.downloads.push(file.clone());
            files.push(file.name.clone().unwrap_or_else(|| "附件".into()));
        } else {
            omitted += 1;
            continue;
        }
        // 引用依赖原消息 ID 和附件描述。不要随引用重传内嵌图、外部 URL 或临时签名。
        file.url = String::new();
        msg.reply_files.push(file);
    }
    if omitted > 0 {
        files.push(format!("另有 {omitted} 个附件未展示"));
    }
    if !files.is_empty() {
        msg.file = Some(files.join("、"));
    }
}

/// 首屏 ACK、历史分页和实时回推可能重叠。保留本地行 ID，快照不覆盖先到的增量。
pub fn merge(
    room: &mut Room,
    messages: Vec<WireMessage>,
    mine: Option<i64>,
    next: &mut u64,
    remote: i64,
    blocked: &Redactions,
) {
    merge_page(room, messages, mine, next, remote, blocked, false);
}

/// 定点上下文与已有消息不重叠时标记缺口，不伪装成连续历史。
pub fn merge_around(
    room: &mut Room,
    messages: Vec<WireMessage>,
    mine: Option<i64>,
    next: &mut u64,
    remote: i64,
    blocked: &Redactions,
) -> bool {
    merge_page(room, messages, mine, next, remote, blocked, true)
}

fn merge_page(
    room: &mut Room,
    messages: Vec<WireMessage>,
    mine: Option<i64>,
    next: &mut u64,
    remote: i64,
    blocked: &Redactions,
    around: bool,
) -> bool {
    let existing = room.messages.len();
    let mut known: HashMap<_, _> = room
        .messages
        .iter()
        .enumerate()
        .map(|(i, m)| (m.remote_id.clone(), i))
        .collect();
    let mut overlapped = false;
    let mut filled = false;
    let mut page = Vec::with_capacity(messages.len());
    for wire in messages {
        if (around && wire.msg_id.is_empty()) || blocked.removed(remote, &wire.msg_id) {
            continue;
        }
        if let Some(&index) = known.get(&wire.msg_id) {
            overlapped |= index < existing;
            let old: &mut Message = if index < existing {
                &mut room.messages[index]
            } else {
                &mut page[index - existing]
            };
            // 既有增量优先；仅补齐先到的无正文标记，保留稳定行键与撤回说明。
            if !old.has_payload()
                && !old.visibility.flash
                && (!old.hidden || blocked.reason(remote, &old.remote_id).is_none())
            {
                let mut updated = convert(wire, mine, old.id, remote, blocked);
                if updated.has_payload() {
                    updated.content_version = old.content_version.wrapping_add(1);
                    if updated.recall_info.is_none() {
                        updated.recall_info = old.recall_info.take();
                    }
                    *old = updated;
                    filled = true;
                }
            }
            continue;
        }
        known.insert(wire.msg_id.clone(), existing + page.len());
        *next += 1;
        page.push(convert(wire, mine, *next, remote, blocked));
    }
    if page.is_empty() && !filled {
        return false;
    }
    // 同秒的历史必须放在现有首条之前，否则再次分页仍会使用上个游标。
    let gap = around && existing > 0 && !overlapped;
    let new_ids: HashSet<u64> = page
        .iter()
        .filter(|_| gap)
        .map(|message| message.id)
        .collect();
    page.append(&mut room.messages);
    page.sort_by_key(|message| message.timestamp_ms);
    if gap {
        for pair in page.windows(2) {
            let left_new = new_ids.contains(&pair[0].id);
            let right_new = new_ids.contains(&pair[1].id);
            if left_new != right_new {
                room.lookup.mark_gap_before(pair[1].id);
                break;
            }
        }
    }
    room.messages = page;
    prune_snapshot(room);
    update_subtitle(room);
    room.lookup.invalidate();
    true
}

/// 更新原行之后，同一条消息的摘要、草稿引用与搜索命中都必须一起更新。
pub fn revised(room: &mut Room, index: usize) {
    let message = &room.messages[index];
    room.lookup.invalidate();
    if room
        .reply
        .as_ref()
        .is_some_and(|reply| reply.id == message.id)
    {
        room.reply = (!message.system).then(|| message.as_reference());
    }
    if index + 1 == room.messages.len() {
        room.mirror.changed();
        room.subtitle = message_preview(message);
    }
    let remote = message.remote_id.clone();
    let system = message.system;
    let author = message
        .reply_author
        .as_deref()
        .unwrap_or(&message.author)
        .to_owned();
    let quote = (!system).then(|| format!("{author}：{}", message.text));
    for other in &mut room.messages {
        if other.quote_id.as_ref() == Some(&remote) {
            other.quote.clone_from(&quote);
            other.quote_author = (!system).then(|| author.clone());
        }
    }
}

pub fn push(
    room: &mut Room,
    wire: WireMessage,
    mine: Option<i64>,
    next: &mut u64,
    remote: i64,
    blocked: &Redactions,
) -> bool {
    if let Some(index) = room
        .messages
        .iter()
        .position(|m| m.remote_id == wire.msg_id)
    {
        let old = &room.messages[index];
        let mut updated = convert(wire, mine, old.id, remote, blocked);
        if updated.visibility.deleted
            && !updated.has_payload()
            && old.has_payload()
            && !updated.hidden
            && !updated.visibility.flash
        {
            let flags = updated.visibility;
            let recall = updated.recall_info.take();
            updated = old.clone();
            updated.set_visibility(flags);
            if recall.is_some() {
                updated.recall_info = recall;
            }
        }
        // 同一个稳定行键可能被更新成另一组图，必须清除其旧缩略图和原图。
        updated.content_version = old.content_version.wrapping_add(1);
        let removed_image = !room.messages[index].images.is_empty();
        room.messages[index] = updated;
        prune_snapshot(room);
        revised(room, index);
        return removed_image;
    }
    *next += 1;
    let at = wire.at;
    let msg = convert(wire, mine, *next, remote, blocked);
    let mention_target = matches!(at, At::Bool(true)).then_some(*next);
    // 当前会话也可能正停在上方读历史；只有视图贴底时才清未读。
    if !msg.mine {
        // 仅在本批未读中累积提及；上批已读后不能让低优先级普通消息再次点亮徽标。
        room.at_me = (room.unread > 0 && room.at_me) || matches!(at, At::Bool(true));
        room.at_all = (room.unread > 0 && room.at_all) || matches!(at, At::All);
        // UpdateRoom 的未读快照可能先于同一条 AddMessage 到达。
        if msg.timestamp_ms > room.counted_through_ms.max(room.read_through_ms) {
            room.unread = room.unread.saturating_add(1);
        }
    }
    room.subtitle = message_preview(&msg);
    room.activity_ms = room.activity_ms.max(msg.timestamp_ms);
    room.messages.push(msg);
    if mention_target.is_some() {
        room.mention_target = mention_target;
    }
    prune_snapshot(room);
    room.lookup.invalidate();
    false
}
