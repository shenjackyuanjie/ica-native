//! 列表只为进入视口的图片解码；限制解码尺寸和常驻缩略图的数量。

use std::collections::VecDeque;
use std::sync::{Arc, Weak};

use cpui::{Bitmap, ClipboardImage, CursorIcon, IconName, Response, Ui};
use image::DynamicImage;

use crate::model::{Message, Picture};
use crate::viewer::{Origin, Viewer, decode};

#[derive(Default)]
pub struct Images {
    thumbnails: VecDeque<(Weak<[u8]>, Option<Bitmap>)>,
}

impl Images {
    // 撤回、替换或淘汰时立即释放失效缩略图；后续图片加载完毕不重解码其余卡片。
    pub fn prune(&mut self) {
        self.thumbnails
            .retain(|(source, _)| source.strong_count() != 0);
    }

    // 只复用同一份编码数据的缩略图，不逐帧哈希或复制原图。
    pub fn get(&mut self, bytes: &Arc<[u8]>) -> Option<Bitmap> {
        let key = Arc::downgrade(bytes);
        if let Some((_, image)) = self.thumbnails.iter().find(|(id, _)| id.ptr_eq(&key)) {
            return image.clone();
        }
        let image = decode(bytes).and_then(|source| {
            let thumb = if source.width() > 640 || source.height() > 640 {
                source.thumbnail(640, 640)
            } else {
                source
            };
            bitmap(thumb)
        });
        if self.thumbnails.len() == 32 {
            self.thumbnails.pop_front();
        }
        self.thumbnails.push_back((key, image.clone()));
        image
    }
}

pub struct Photo<'a> {
    pub origin: Origin,
    pub messages: &'a [Message],
    pub images: &'a mut Images,
    pub viewer: &'a mut Viewer,
    pub request: &'a mut Option<(u64, usize)>,
}

impl Photo<'_> {
    pub fn show(
        self,
        ui: &mut Ui<'_>,
        message: &Message,
        width: f32,
        mut menu: impl FnMut(&mut Ui<'_>, &Response, usize),
    ) {
        let count = message.images.len();
        if count == 0 {
            return;
        }
        let cols = match count {
            1 => 1,
            2 | 4 => 2,
            _ if width < 290.0 => 2,
            _ => 3,
        };
        let gap = 5.0;
        let cell = ((width.min(420.0) + gap) / cols as f32 - gap).min(320.0);
        ui.column().gap(gap).children(|ui| {
            for (row, pics) in message.images.chunks(cols).enumerate() {
                ui.row().gap(gap).children(|ui| {
                    for (col, pic) in pics.iter().enumerate() {
                        let slot = row * cols + col;
                        ui.key(slot, |ui| {
                            let image = pic.display_bytes().and_then(|b| {
                                self.viewer.frame(ui, b).or_else(|| self.images.get(b))
                            });
                            // 远程图片与占位尺寸相同。点按加载、失败、重试都不改变行高。
                            let (w, h) = if count == 1
                                && pic.remote.is_none()
                                && let Some(img) = &image
                            {
                                fitted(img, cell, 240.0)
                            } else {
                                (cell, (cell * 0.75).clamp(96.0, 210.0))
                            };
                            let bg = ui.theme().muted;
                            let tile = ui
                                .column()
                                .size(w, h)
                                .center()
                                .rounded(8)
                                .bg(bg)
                                .overflow_hidden();
                            if let Some(image) = image {
                                let (iw, ih) = fitted(&image, w, h);
                                let (_, photo) = tile.children_with_response(|ui| {
                                    ui.image(&image).size(iw, ih).alt(label(
                                        "消息图片",
                                        slot,
                                        count,
                                    ));
                                });
                                self.viewer.note_tile(&photo);
                                ui.tooltip(&photo, label("查看图片", slot, count));
                                if photo.hovered() {
                                    ui.set_cursor(CursorIcon::ZoomIn);
                                }
                                if photo.clicked() {
                                    self.viewer.open(
                                        ui,
                                        self.origin,
                                        message,
                                        slot,
                                        crate::viewer::room_pictures(self.messages),
                                    );
                                }
                                menu(ui, &photo, slot);
                            } else if tile.children(|ui| placeholder(ui, pic, w, slot, count)) {
                                *self.request = Some((message.id, slot));
                            }
                        });
                    }
                });
            }
        });
    }
}

fn label(action: &str, slot: usize, count: usize) -> String {
    if count == 1 {
        action.to_owned()
    } else {
        format!("{action} {}/{count}", slot + 1)
    }
}

fn placeholder(ui: &mut Ui<'_>, pic: &Picture, width: f32, slot: usize, count: usize) -> bool {
    if pic.loading {
        ui.spinner();
        ui.text("加载中").text_sm().muted();
        return false;
    }
    if pic.remote.is_none() {
        ui.icon(IconName::FileImage);
        ui.text(pic.error.unwrap_or("图片无法显示"))
            .text_sm()
            .muted()
            .line_clamp(2);
        return false;
    }
    let (name, icon) = if let Some(reason) = pic.error {
        ui.text(reason)
            .text_sm()
            .muted()
            .line_clamp(2)
            .tooltip(reason);
        ("重试加载", IconName::Refresh)
    } else {
        ("加载图片", IconName::Download)
    };
    let button = ui
        .button(name)
        .small()
        .outline()
        .aria_label(label(name, slot, count));
    let button = if width >= 115.0 {
        button.icon(icon)
    } else {
        button
    };
    button.clicked()
}

fn fitted(image: &Bitmap, width: f32, height: f32) -> (f32, f32) {
    let (w, h) = image.size();
    let factor = (width / w as f32).min(height / h as f32).min(1.0);
    ((w as f32 * factor).max(1.0), (h as f32 * factor).max(1.0))
}

fn bitmap(image: DynamicImage) -> Option<Bitmap> {
    Bitmap::from_rgba(image.width(), image.height(), image.into_rgba8().into_raw())
}

pub fn copy(ui: &mut Ui<'_>, bytes: &[u8]) {
    if let Some(image) = decode(bytes)
        .and_then(bitmap)
        .as_ref()
        .and_then(ClipboardImage::from_bitmap)
    {
        ui.copy_image(image);
        ui.toast("已复制图片");
    } else {
        ui.toast("图片无法复制");
    }
}
