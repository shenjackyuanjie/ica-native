//! 列表只为进入视口的图片解码；限制解码尺寸和常驻缩略图的数量。

use cpui::{Bitmap, ClipboardImage, CursorIcon, Response, Ui};
use image::DynamicImage;
use std::collections::VecDeque;

use crate::viewer::{Origin, Viewer, decode};

#[derive(Default)]
pub struct Images {
    thumbnails: VecDeque<(Origin, Option<Bitmap>)>,
}

impl Images {
    // 按消息键取缩略图，避免在每次滚动时读取整张原图；更新或撤回时由外层清缓存。
    fn get(&mut self, key: Origin, bytes: &[u8]) -> Option<Bitmap> {
        if let Some((_, image)) = self.thumbnails.iter().find(|(id, _)| *id == key) {
            return image.clone();
        }
        let image = decode(bytes).and_then(|source| {
            let thumb = if source.width() > 960 || source.height() > 960 {
                source.thumbnail(960, 960)
            } else {
                source
            };
            bitmap(thumb)
        });
        if self.thumbnails.len() == 16 {
            self.thumbnails.pop_front();
        }
        self.thumbnails.push_back((key, image.clone()));
        image
    }
}

pub struct Photo<'a> {
    pub origin: Origin,
    pub images: &'a mut Images,
    pub viewer: &'a mut Viewer,
}

impl Photo<'_> {
    pub fn show(self, ui: &mut Ui<'_>, bytes: &[u8], width: f32) -> Option<Response> {
        let Some(image) = self.images.get(self.origin, bytes) else {
            ui.text("图片无法显示").muted().text_sm();
            return None;
        };
        let (w, h) = fitted(&image, width.min(320.0), 240.0);
        let (_, photo) = ui
            .column()
            .size(w, h)
            .rounded(8)
            .overflow_hidden()
            .children_with_response(|ui| {
                ui.image(&image).size(w, h).alt("消息图片");
            });
        ui.tooltip(&photo, "查看图片");
        if photo.hovered() {
            ui.set_cursor(CursorIcon::ZoomIn);
        }
        if photo.clicked() {
            self.viewer.open(ui, self.origin, bytes);
        }
        Some(photo)
    }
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
