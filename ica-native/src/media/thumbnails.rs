//! 所有窗口共用一份静态缩略图。按编码数据的分配身份复用，不持有消息或原图。

#[cfg(test)]
#[path = "tests/thumbnails.rs"]
mod tests;

use cpui::Bitmap;
use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
    time::Instant,
};

use crate::media::viewer::display_image;

// 单图气泡最大宽度 320 逻辑像素，保留 1.5 倍像素密度。
const SIDE: u32 = 480;
const MAX_BYTES: usize = super::THUMBNAIL_CACHE_BYTES;
const MAX_ENTRIES: usize = 256;

#[derive(Default)]
pub struct Thumbnails {
    entries: VecDeque<(Weak<[u8]>, Option<Bitmap>)>,
}

impl Thumbnails {
    pub fn prune(&mut self) {
        self.entries.retain(|(key, _)| key.strong_count() != 0);
    }

    pub fn get(&mut self, bytes: &Arc<[u8]>) -> Option<Bitmap> {
        let key = Arc::downgrade(bytes);
        if let Some(i) = self.entries.iter().position(|(id, _)| id.ptr_eq(&key)) {
            let hit = self.entries.remove(i)?;
            let bitmap = hit.1.clone();
            self.entries.push_back(hit);
            return bitmap;
        }
        let started = Instant::now();
        let image = display_image(bytes, SIDE as u16).and_then(|source| {
            let pixels = if source.width().max(source.height()) > SIDE {
                source.thumbnail(SIDE, SIDE)
            } else {
                source
            }
            .into_rgba8();
            Bitmap::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())
        });
        tracing::debug!(
            bytes = bytes.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            success = image.is_some(),
            "图片 UI 缩略图解码结束"
        );
        self.prune();
        self.entries.push_back((key, image.clone()));
        // 从最近使用的一端算起，坏图也占一个槽，避免逐帧反复解码。
        let mut remaining = MAX_BYTES;
        let keep = self
            .entries
            .iter()
            .rev()
            .take(MAX_ENTRIES)
            .take_while(|(_, image)| {
                let size = image.as_ref().map_or(0, |bitmap| {
                    let (w, h) = bitmap.size();
                    w as usize * h as usize * 4
                });
                if size > remaining {
                    return false;
                }
                remaining -= size;
                true
            })
            .count();
        self.entries.drain(..self.entries.len() - keep);
        image
    }
}
