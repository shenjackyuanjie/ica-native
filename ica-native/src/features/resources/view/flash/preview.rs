//! 仅以目录缩略图连续看图，不走聊天原图、取下载地址或文件传输路径。

use crate::features::resources::browse::FlashEntry;
use crate::features::resources::browse::flash_thumbnail::{Preview, Thumbnails};
use cpui::{IconName, Key, Ui};
use std::sync::Arc;

#[derive(Clone)]
pub struct Gallery {
    images: Arc<[usize]>,
    cursor: usize,
}

impl Gallery {
    pub fn from_row(files: &[FlashEntry], row: usize) -> Option<Self> {
        let images: Arc<[usize]> = files
            .iter()
            .enumerate()
            .filter_map(|(i, file)| file.is_image().then_some(i))
            .collect();
        let cursor = images.binary_search(&row).ok()?;
        Some(Self { images, cursor })
    }
}

pub fn show(
    ui: &mut Ui<'_>,
    files: &[FlashEntry],
    thumbnails: &mut Thumbnails,
    gallery: &mut Gallery,
    fetch: bool,
) -> bool {
    if ui.take_key(Key::Escape) {
        return false;
    }
    let previous = ui.take_key(Key::Left);
    let next = ui.take_key(Key::Right);
    let (window_w, window_h) = ui.window_size();
    let theme = ui.theme();
    ui.column().fill().gap(10).children(|ui| {
        let mut close = false;
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            close = ui
                .button("返回目录")
                .icon(IconName::ChevronLeft)
                .outline()
                .small()
                .clicked();
            ui.spacer();
            if ui
                .button("上一张")
                .icon(IconName::ChevronLeft)
                .small()
                .disabled(gallery.cursor == 0)
                .clicked()
                || previous
            {
                gallery.cursor = gallery.cursor.saturating_sub(1);
            }
            if ui
                .button("下一张")
                .icon_end(IconName::ChevronRight)
                .small()
                .disabled(gallery.cursor + 1 == gallery.images.len())
                .clicked()
                || next
            {
                gallery.cursor = (gallery.cursor + 1).min(gallery.images.len() - 1);
            }
        });
        if close {
            return false;
        }
        let row = gallery.images[gallery.cursor];
        let Some(file) = files.get(row).filter(|file| file.is_image()) else {
            return false;
        };
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(&file.name).font_semibold().truncate();
            ui.spacer();
            ui.text(format!("{} / {}", gallery.cursor + 1, gallery.images.len()))
                .text_sm()
                .muted();
        });
        let image = thumbnails.preview(ui, row, file, fetch);
        ui.column()
            .fill()
            .center()
            .gap(8)
            .rounded_md()
            .overflow_hidden()
            .bg(theme.muted)
            .children(|ui| match image {
                Preview::Ready(bitmap) => {
                    let (w, h) = bitmap.size();
                    let available_w = (window_w - 44.0).max(1.0);
                    let available_h = (window_h - 144.0 - 2.0 * theme.font_size).max(1.0);
                    let scale = (available_w / w as f32)
                        .min(available_h / h as f32)
                        .min(1.0);
                    ui.image(&bitmap)
                        .size(w as f32 * scale, h as f32 * scale)
                        .alt(format!("{}的缩略图", file.name));
                }
                state => {
                    ui.icon(IconName::Image)
                        .size(44)
                        .text_color(theme.muted_foreground);
                    ui.text(if matches!(state, Preview::Loading) {
                        "正在加载缩略图…"
                    } else {
                        "无可用缩略图"
                    })
                    .text_sm()
                    .muted();
                }
            });
        ui.text("仅显示 QQ 闪传提供的缩略图 · ← / → 切换")
            .text_sm()
            .muted();
        true
    })
}
