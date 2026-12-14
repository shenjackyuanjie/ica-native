//! 消息图查看器：只消费内存中的编码数据，多个聊天窗口共享一个大图窗口。

mod opened;
mod original;
mod state;
#[cfg(test)]
#[path = "tests/viewer.rs"]
mod tests;

use std::io::Cursor;

use cpui::{IconName, Ui, Window};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};

use crate::media::Remote;
use crate::model::{MAX_IMAGE_BYTES, Message, Picture, Room};

pub use original::show;
pub use state::Viewer;

/// 底部工具条高度；舞台按此行高扣减可视区。
pub const BAR: f32 = 56.0;

pub fn window() -> Window {
    Window::named("viewer")
}

/// 缩略图、待发送预览与大图共用同一套限制，在分配像素前同时检查边长和总量。
pub fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    bounded_decode(bytes, 16384, 16 * 1024 * 1024)
}

pub fn bounded_decode(bytes: &[u8], side: u32, pixels_limit: u64) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some((pixels_limit * 8).min(96 * 1024 * 1024));
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    if !(1..=pixels_limit).contains(&pixels) || decoder.total_bytes() > 64 * 1024 * 1024 {
        return None;
    }
    DynamicImage::from_decoder(decoder).ok()
}

/// 不用数组下标或当前选中会话识别已打开图片：窗口存续期间列表可重排。
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Origin {
    pub account: usize,
    pub room: i64,
    pub message: u64,
}

impl Origin {
    fn room(self, rooms: &[Room]) -> Option<&Room> {
        rooms
            .iter()
            .find(|r| r.account == self.account && r.id == self.room)
    }

    fn find(self, rooms: &[Room]) -> Option<&Message> {
        self.room(rooms)?
            .messages
            .iter()
            .find(|msg| msg.id == self.message && !msg.system && !msg.hidden)
    }
}

/// 仅在打开或内容失效时枚举会话，日常重绘只使用轻量的消息键和槽号。
pub fn room_pictures(messages: &[Message]) -> impl Iterator<Item = (u64, usize, &Picture)> {
    messages
        .iter()
        .filter(|m| !m.system && !m.hidden)
        .flat_map(|m| {
            m.images
                .iter()
                .enumerate()
                .map(move |(slot, pic)| (m.id, slot, pic))
        })
}

/// 可复制的图片链接：只有远程图有源地址，内嵌或本地图片没有。
pub fn source_url(picture: &Picture) -> Option<&str> {
    picture.remote.as_ref().map(Remote::source_url)
}

/// 定位目标：原会话仍在、消息还在本地列表里，才允许跳回聊天。
/// 窗口存续期间会话可能重排或被关闭，所以每次重新按账号和会话键查找。
pub fn locate_target(rooms: &[Room], origin: Origin) -> Option<(usize, u64)> {
    let index = rooms
        .iter()
        .position(|room| room.account == origin.account && room.id == origin.room)?;
    let message = rooms[index]
        .messages
        .iter()
        .any(|message| message.id == origin.message && !message.system && !message.hidden);
    message.then_some((index, origin.message))
}

pub fn button(ui: &mut Ui<'_>, name: &str, icon: IconName) -> bool {
    ui.button(name)
        .ghost()
        .icon(icon)
        .icon_only()
        .tooltip(name)
        .clicked()
}
