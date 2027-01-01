//! 已打开的图片、页码定位与横滑判定。

use std::{
    collections::HashSet,
    sync::{Arc, Weak},
    time::Duration,
};

use cpui::{Bitmap, IconName, Key, Ui};
use sha2::{Digest, Sha256};

use crate::media::viewer::original::Preview;
use crate::media::viewer::{BAR, Origin, display_image, room_pictures};
use crate::model::{Message, Picture, Room};

pub struct Opened {
    pub origin: Origin,
    pub slot: usize,
    // 相册可进一步限制月份和类型。重复图片仍按消息和附件槽分别定位。
    pub loaded: Vec<(u64, usize)>,
    pub cursor: usize,
    pub sticker: bool,
    pub preview: Option<Preview>,
    pub digest: [u8; 32],
    pub source: Weak<[u8]>,
    pub bitmap: Bitmap,
}

impl Opened {
    pub fn new(origin: Origin, message: &Message, slot: usize) -> Option<Self> {
        if message.hidden || message.system {
            return None;
        }
        let pic = message.images.get(slot)?;
        let bytes = pic.display_bytes()?;
        let pixels = display_image(bytes, 1440)?.into_rgba8();
        let bitmap = Bitmap::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())?;
        Some(Self {
            origin,
            slot,
            bitmap,
            preview: Preview::new(pic),
            digest: Sha256::digest(bytes).into(),
            source: Arc::downgrade(bytes),
            loaded: Vec::new(),
            cursor: 0,
            sticker: message.images[slot].sticker,
        })
    }

    pub fn pages<'a>(
        sticker: bool,
        items: impl Iterator<Item = (u64, usize, &'a Picture)>,
    ) -> impl Iterator<Item = (u64, usize)> {
        items.filter_map(move |(id, slot, picture)| {
            (picture.sticker == sticker && picture.display_bytes().is_some()).then_some((id, slot))
        })
    }

    pub fn locate(&mut self) -> bool {
        let key = (self.origin.message, self.slot);
        let Some(index) = self.loaded.iter().position(|&p| p == key) else {
            return false;
        };
        self.cursor = index;
        true
    }

    /// 按消息槽识别重复点击，同时判断槽内仍是同一份图片。
    pub fn matches_picture(&self, picture: &Picture) -> bool {
        self.sticker == picture.sticker
            && self.preview.as_ref().is_none_or(|p| p.matches(picture))
            && picture.display_bytes().is_some_and(|bytes| {
                self.source.ptr_eq(&Arc::downgrade(bytes))
                    || <[u8; 32]>::from(Sha256::digest(bytes)) == self.digest
            })
    }

    pub fn refresh(&mut self, rooms: &[Room]) -> bool {
        let Some(message) = self.origin.find(rooms) else {
            return false;
        };
        let Some(pic) = message.images.get(self.slot) else {
            return false;
        };
        if let Some(preview) = &self.preview {
            if !preview.matches(pic) {
                return false;
            }
            if pic.bytes.is_some() {
                let Some(mut original) = Self::new(self.origin, message, self.slot) else {
                    return false;
                };
                original.loaded = std::mem::take(&mut self.loaded);
                *self = original;
            } else {
                self.preview = Preview::new(pic);
            }
        }
        let Some(bytes) = pic.display_bytes() else {
            return false;
        };
        if !self.source.ptr_eq(&Arc::downgrade(bytes)) {
            if <[u8; 32]>::from(Sha256::digest(bytes)) != self.digest {
                return false;
            }
            self.source = Arc::downgrade(bytes);
        }
        let Some(room) = self.origin.room(rooms) else {
            return false;
        };
        let available: HashSet<_> =
            Self::pages(self.sticker, room_pictures(&room.messages)).collect();
        self.loaded.retain(|key| available.contains(key));
        self.locate()
    }

    pub fn navigation(&self, ui: &mut Ui<'_>, swipe: f32, loop_images: bool) -> Option<usize> {
        if self.loaded.len() < 2 {
            return None;
        }
        let index = self.cursor;
        let count = self.loaded.len();
        let previous = index.checked_sub(1).or(loop_images.then_some(count - 1));
        let following = if index + 1 < count {
            Some(index + 1)
        } else {
            loop_images.then_some(0)
        };
        let arrow = |ui: &mut Ui<'_>, target: Option<usize>, name, icon, key, swiped| {
            let clicked = ui
                .button(name)
                .ghost()
                .icon(icon)
                .icon_only()
                .tooltip(name)
                .disabled(target.is_none())
                .clicked();
            if clicked || swiped || ui.key_pressed(key) {
                target
            } else {
                None
            }
        };
        let mut next = None;
        ui.row()
            .absolute()
            .bottom(BAR + 12.0)
            .inset_x(0)
            .justify_center()
            .children(|ui| {
                ui.row()
                    .rounded_full()
                    .bg_surface()
                    .shadow_sm()
                    .items_center()
                    .gap(8)
                    .px(6)
                    .py(2)
                    .children(|ui| {
                        next = arrow(
                            ui,
                            previous,
                            "上一张",
                            IconName::ChevronLeft,
                            Key::Left,
                            swipe < 0.0,
                        );
                        ui.text(format_args!("{} / {}", index + 1, count))
                            .tabular_nums(true)
                            .tooltip(if self.sticker {
                                "仅浏览已加载的表情"
                            } else {
                                "仅浏览已加载的普通图片"
                            });
                        next = arrow(
                            ui,
                            following,
                            "下一张",
                            IconName::ChevronRight,
                            Key::Right,
                            swipe > 0.0,
                        )
                        .or(next);
                    });
            });
        next
    }
}

/// 一次横滑只翻一页；惯性事件持续到来时不重复触发。
#[derive(Default)]
pub struct Swipe {
    last: Duration,
    distance: f32,
    fired: bool,
}

impl Swipe {
    pub fn step(&mut self, now: Duration, delta: f32) -> f32 {
        if now.saturating_sub(self.last) > Duration::from_millis(220) {
            *self = Self::default();
        }
        self.last = now;
        self.distance += delta;
        if !self.fired && self.distance.abs() >= 48.0 {
            self.fired = true;
            return self.distance;
        }
        0.0
    }
}
