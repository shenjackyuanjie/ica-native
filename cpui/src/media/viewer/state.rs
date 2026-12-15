//! 查看器窗口状态、缩放手势、工具条与翻页。

use std::sync::Arc;
use std::time::Duration;

use cpui::{
    AppControl, Bitmap, ClipboardImage, CursorIcon, FileDialog, FileDialogOutcome, IconName, Key,
    Options, Shortcut, Ui,
};

use crate::media::motion::Motion;
use crate::media::viewer::opened::{Opened, Swipe};
use crate::media::viewer::{BAR, Origin, button, source_url, window};
use crate::model::{Message, Picture, Room};

#[derive(Default)]
pub struct Viewer {
    swipe: Swipe,
    pub opened: Option<Opened>,
    pub gallery: bool,
    motion: Motion,
    tile_delay: Option<Duration>,
    animated_tiles: Vec<(cpui::Rect, Duration)>,
    paused_at: Option<Duration>,
    offset: Duration,
    // 无手动缩放时随窗口自动适配；位移相对视口中心。
    scale: Option<f32>,
    shift: (f32, f32),
    drag: Option<(f32, f32)>,
    pending_save: bool,
    pub request_original: bool,
    // 定位要改动会话与历史锚点，只在这里记意图，交给持有 Chat 的调用方执行。
    pub locate: bool,
    // 系统查看器待打开的原图来源键；远程图只有预览时不立即打开，等原图字节到位。
    pub system_open: Option<crate::media::viewer::SystemOriginal>,
}

impl Viewer {
    /// 虚拟列表也会预构建相邻行，先取帧，等可见范围确定后再统一调度。
    pub fn frame(&mut self, ui: &mut Ui<'_>, bytes: &Arc<[u8]>) -> Option<Bitmap> {
        let frame = self.motion.frame(ui, bytes, ui.elapsed());
        self.tile_delay = frame.as_ref().map(|(_, delay)| *delay);
        frame.map(|(image, _)| image)
    }

    pub fn note_tile(&mut self, photo: &cpui::Response) {
        if let Some(delay) = self.tile_delay.take() {
            self.animated_tiles.push((photo.rect(), delay));
        }
    }

    pub fn finish_list(&mut self, ui: &mut Ui<'_>, list: &cpui::Response) {
        if let Some(delay) = self.visible_delay(list.rect()) {
            ui.request_repaint_after(delay);
        }
    }

    fn visible_delay(&mut self, viewport: cpui::Rect) -> Option<Duration> {
        self.tile_delay = None;
        self.animated_tiles
            .drain(..)
            .filter_map(|(rect, delay)| {
                let overlap = rect.intersect(viewport);
                (overlap.w > 0.0 && overlap.h > 0.0).then_some(delay)
            })
            .min()
    }

    pub fn open<'a>(
        &mut self,
        ui: &mut Ui<'_>,
        origin: Origin,
        message: &Message,
        slot: usize,
        items: impl Iterator<Item = (u64, usize, &'a Picture)>,
    ) {
        let mut opened = Opened::new(origin, message, slot);
        if let Some(image) = &mut opened {
            image.loaded = Opened::pages(image.sticker, items).collect();
            if !image.locate() {
                image.loaded.clear();
            }
        }
        *self = Self {
            request_original: opened.as_ref().is_some_and(|image| image.preview.is_some()),
            opened,
            motion: std::mem::take(&mut self.motion),
            ..Default::default()
        };
        ui.open_window(
            window(),
            Options::new("查看图片")
                .size(860, 640)
                .min_size(400, 250)
                .centered()
                .locale(ui.locale()),
        );
    }

    pub fn update(&mut self, app: &mut AppControl<'_>) {
        self.motion.collect();
        if !app.windows().contains(&window()) {
            self.opened = None;
        }
    }

    /// 仅在收到潜在变更时校验，不逐帧遍历消息或复制原图。先清空位图再申请关闭，
    /// 即使窗口尚有未处理的复制快捷键，也不能拿到已经失效的图片。
    pub fn sync(&mut self, app: &mut AppControl<'_>, rooms: &[Room]) {
        self.motion.collect();
        if self
            .opened
            .as_mut()
            .is_some_and(|image| !image.refresh(rooms))
        {
            self.opened = None;
            app.close_window(window());
        }
    }

    pub fn show(&mut self, ui: &mut Ui<'_>, rooms: &[Room], reading: crate::preferences::Reading) {
        if ui.key_pressed(Key::Escape) {
            ui.close_window();
        }
        let Some(opened) = &self.opened else {
            ui.column().fill().center().gap(16).children(|ui| {
                ui.text("图片已损坏、格式不受支持或超过大小限制");
                if ui.button("关闭").clicked() {
                    ui.close_window();
                }
            });
            return;
        };
        if self.pending_save {
            match ui.file_dialog_outcome("viewer-save-image") {
                Some(FileDialogOutcome::Chosen(paths)) => {
                    self.pending_save = false;
                    if let Some(path) = paths.first()
                        && let Some(bytes) = opened.source.upgrade()
                    {
                        if std::fs::write(path, bytes.as_ref()).is_ok() {
                            ui.toast("已保存图片").success();
                        } else {
                            ui.toast("保存图片失败，请检查权限").warning();
                        }
                    }
                }
                Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                    self.pending_save = false;
                }
                Some(_) | None => {}
            }
        }
        let now = ui.elapsed();
        let playhead = self.paused_at.unwrap_or(now).saturating_sub(self.offset);
        let animated = opened.source.upgrade().and_then(|bytes| {
            let (bitmap, delay) = self.motion.frame(ui, &bytes, playhead)?;
            if self.paused_at.is_none() {
                ui.request_repaint_after(delay);
            }
            Some(bitmap)
        });
        let bitmap = animated.as_ref().unwrap_or(&opened.bitmap);
        let mut switch = None;
        let mut swipe = 0.0;
        let (iw, ih) = bitmap.size();
        let (w, h) = ui.window_size();
        let h = (h - BAR).max(1.0);
        let fit = (w / iw as f32).min(h / ih as f32).min(1.0);
        let scale = self.scale.unwrap_or(fit);
        let (pw, ph) = (iw as f32 * scale, ih as f32 * scale);
        let (dx, dy) = ((pw - w).max(0.0) * 0.5, (ph - h).max(0.0) * 0.5);
        self.shift.0 = self.shift.0.clamp(-dx, dx);
        self.shift.1 = self.shift.1.clamp(-dy, dy);
        let (x, y) = ((w - pw) * 0.5 + self.shift.0, (h - ph) * 0.5 + self.shift.1);
        let mut zoom = None;
        let mut cursor = (w * 0.5, h * 0.5);
        ui.column().fill().children(|ui| {
            let ((), stage) = ui
                .column()
                .fill()
                .overflow_hidden()
                .children_with_response(|ui| {
                    ui.column()
                        .absolute()
                        .left(x)
                        .top(y)
                        .size(pw, ph)
                        .children(|ui| {
                            ui.image(bitmap).size(pw, ph).alt("消息图片");
                        });
                });
            ui.grab(&stage);
            if stage.hovered() {
                ui.set_cursor(if stage.pressed() {
                    CursorIcon::Grabbing
                } else if dx + dy > 0.0 {
                    CursorIcon::Grab
                } else {
                    CursorIcon::ZoomIn
                });
            }
            if !reading.disable_gestures
                && let Some(pinch) = ui.pinch_on(&stage)
            {
                zoom = Some(scale * pinch.factor);
                cursor = pinch.center;
            } else if stage.hovered() && ui.input().scroll_x.abs() > ui.input().scroll.abs() {
                if !reading.disable_gestures && !reading.single_image && !stage.pressed() {
                    swipe = self.swipe.step(now, ui.input().scroll_x);
                }
            } else if stage.hovered() && ui.input().scroll != 0.0 {
                zoom = Some(scale * (-ui.input().scroll / 400.0).exp());
                cursor = ui.pointer().unwrap_or(cursor);
            }
            if stage.pressed()
                && let Some(point) = ui.pointer()
            {
                if let Some(last) = self.drag {
                    self.shift.0 += point.0 - last.0;
                    self.shift.1 += point.1 - last.1;
                    if point != last {
                        ui.request_repaint();
                    }
                }
                self.drag = Some(point);
            } else {
                self.drag = None;
            }

            ui.row()
                .w_fill()
                .h(BAR)
                .bg_surface()
                .items_center()
                .gap(6)
                .px(12)
                .children(|ui| {
                    if w >= 580.0 {
                        ui.text(format_args!("{iw} × {ih}")).text_sm().muted();
                    }
                    ui.spacer();
                    if animated.is_some() {
                        if let Some(paused) = self.paused_at {
                            if button(ui, "播放动图", IconName::Play) {
                                self.offset += now.saturating_sub(paused);
                                self.paused_at = None;
                                ui.request_repaint();
                            }
                        } else if button(ui, "暂停动图", IconName::Pause) {
                            self.paused_at = Some(now);
                            ui.request_repaint();
                        }
                    }
                    if button(ui, "缩小", IconName::ZoomOut) {
                        zoom = Some(scale / 1.25);
                    }
                    if ui
                        .button(format_args!("{:.0}%", scale * 100.0))
                        .ghost()
                        .w(72)
                        .tooltip("原始大小")
                        .clicked()
                    {
                        zoom = Some(1.0);
                    }
                    if button(ui, "放大", IconName::ZoomIn) {
                        zoom = Some(scale * 1.25);
                    }
                    if button(ui, "适应窗口", IconName::Expand) || stage.double_clicked() {
                        zoom = Some(if stage.double_clicked() && self.scale.is_none() {
                            1.0_f32.max(fit * 2.0)
                        } else {
                            fit
                        });
                    }
                    ui.spacer();
                    if let Some(preview) = &opened.preview {
                        if preview.controls(ui) {
                            self.request_original = true;
                        }
                    } else {
                        if (button(ui, "复制图片", IconName::Copy)
                            || ui.shortcut_pressed(Shortcut::command('c')))
                            && let Some(image) = ClipboardImage::from_bitmap(bitmap)
                        {
                            ui.copy_image(image);
                            ui.toast("已复制图片");
                        }
                        if button(ui, "保存图片", IconName::Save)
                            || ui.shortcut_pressed(Shortcut::command('s'))
                        {
                            let ext = opened
                                .source
                                .upgrade()
                                .and_then(|bytes| image::guess_format(bytes.as_ref()).ok())
                                .map_or("png", |fmt| match fmt {
                                    image::ImageFormat::Jpeg => "jpg",
                                    image::ImageFormat::Gif => "gif",
                                    image::ImageFormat::WebP => "webp",
                                    _ => "png",
                                });
                            self.pending_save = true;
                            ui.show_file_dialog(
                                "viewer-save-image",
                                FileDialog::save_file()
                                    .title("保存图片")
                                    .file_name(format!("ica-image.{ext}")),
                            );
                        }
                    }
                    if button(ui, "复制图片链接", IconName::Link) {
                        // 只有远程图有源地址；内嵌与本地图片不伪造链接。
                        match opened
                            .origin
                            .find(rooms)
                            .and_then(|message| message.images.get(opened.slot))
                            .and_then(source_url)
                        {
                            Some(url) => {
                                ui.copy_text(url);
                                ui.toast("已复制图片链接");
                            }
                            None => {
                                ui.toast("该图片没有可复制的链接").warning();
                            }
                        }
                    }
                    if button(ui, "在聊天中定位", IconName::Search) {
                        self.locate = true;
                    }
                    if button(ui, "关闭", IconName::Close) {
                        ui.close_window();
                    }
                });
            if !reading.single_image {
                switch = opened.navigation(ui, swipe);
            }
        });
        if let Some(cursor) = switch {
            let (id, slot) = opened.loaded[cursor];
            let origin = Origin {
                message: id,
                ..opened.origin
            };
            if let Some(message) = origin.find(rooms)
                && message
                    .images
                    .get(slot)
                    .is_some_and(|pic| pic.sticker == opened.sticker)
                && let Some(mut next) = Opened::new(origin, message, slot)
            {
                next.loaded = self.opened.take().unwrap().loaded;
                next.cursor = cursor;
                *self = Self {
                    opened: Some(next),
                    gallery: self.gallery,
                    swipe: std::mem::take(&mut self.swipe),
                    motion: std::mem::take(&mut self.motion),
                    ..Default::default()
                };
                ui.request_repaint();
            } else {
                ui.toast("此图片暂时无法显示");
            }
        } else if let Some(next) = zoom {
            let next = next.clamp(fit, 8.0);
            // 以鼠标或捏合中心为缩放原点，避免放大后丢失正在看的细节。
            self.shift.0 +=
                (cursor.0 - x) * (1.0 - next / scale) + (next - scale) * iw as f32 * 0.5;
            self.shift.1 +=
                (cursor.1 - y) * (1.0 - next / scale) + (next - scale) * ih as f32 * 0.5;
            self.scale = (next > fit).then_some(next);
            ui.request_repaint();
        }
    }
}
