//! 消息图查看器：只消费内存中的编码数据，多个聊天窗口共享一个大图窗口。

#[cfg(test)]
#[path = "viewer/tests/viewer.rs"]
mod tests;

use std::io::Cursor;

use cpui::{
    AppControl, Bitmap, ClipboardImage, CursorIcon, IconName, Key, Options, Shortcut, Ui, Window,
};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use sha2::{Digest, Sha256};

use crate::model::Room;

pub fn window() -> Window {
    Window::named("viewer")
}

/// 缩略图、待发送预览与大图共用同一套限制，在分配像素前同时检查边长和总量。
pub fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    if bytes.len() > 16 * 1024 * 1024 {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    if !(1..=16 * 1024 * 1024).contains(&pixels) || decoder.total_bytes() > 64 * 1024 * 1024 {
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

struct Opened {
    origin: Origin,
    digest: [u8; 32],
    bitmap: Bitmap,
}

impl Opened {
    fn current(&self, rooms: &[Room]) -> bool {
        let key = self.origin;
        rooms
            .iter()
            .find(|room| room.account == key.account && room.id == key.room)
            .and_then(|room| {
                room.messages
                    .iter()
                    .find(|msg| msg.id == key.message && !msg.system)
            })
            .and_then(|msg| msg.image.as_deref())
            .is_some_and(|bytes| <[u8; 32]>::from(Sha256::digest(bytes)) == self.digest)
    }
}

#[derive(Default)]
pub struct Viewer {
    opened: Option<Opened>,
    // 无手动缩放时随窗口自动适配；位移相对视口中心。
    scale: Option<f32>,
    shift: (f32, f32),
    drag: Option<(f32, f32)>,
}

const BAR: f32 = 56.0;

impl Viewer {
    pub fn open(&mut self, ui: &mut Ui<'_>, origin: Origin, bytes: &[u8]) {
        *self = Self::default();
        self.opened = decode(bytes).and_then(|image| {
            let pixels = image.into_rgba8();
            let bitmap = Bitmap::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())?;
            Some(Opened {
                origin,
                digest: Sha256::digest(bytes).into(),
                bitmap,
            })
        });
        ui.open_window(
            window(),
            Options::new("查看图片")
                .size(860, 640)
                .min_size(400, 250)
                .centered(),
        );
    }

    pub fn update(&mut self, app: &mut AppControl<'_>) {
        if !app.windows().contains(&window()) {
            self.opened = None;
        }
    }

    /// 仅在收到潜在变更时校验，不逐帧遍历消息或复制原图。先清空位图再申请关闭，
    /// 即使窗口尚有未处理的复制快捷键，也不能拿到已经失效的图片。
    pub fn sync(&mut self, app: &mut AppControl<'_>, rooms: &[Room]) {
        if self
            .opened
            .as_ref()
            .is_some_and(|image| !image.current(rooms))
        {
            self.opened = None;
            app.close_window(window());
        }
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) {
        if ui.key_pressed(Key::Escape) {
            ui.close_window();
        }
        let Some(Opened { bitmap, .. }) = &self.opened else {
            ui.column().fill().center().gap(16).children(|ui| {
                ui.text("图片已损坏、格式不受支持或超过大小限制");
                if ui.button("关闭").clicked() {
                    ui.close_window();
                }
            });
            return;
        };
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
            let (_, stage) = ui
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
            if let Some(pinch) = ui.pinch_on(&stage) {
                zoom = Some(scale * pinch.factor);
                cursor = pinch.center;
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
                    if (button(ui, "复制图片", IconName::Copy)
                        || ui.shortcut_pressed(Shortcut::command('c')))
                        && let Some(image) = ClipboardImage::from_bitmap(bitmap)
                    {
                        ui.copy_image(image);
                        ui.toast("已复制图片");
                    }
                    if button(ui, "关闭", IconName::Close) {
                        ui.close_window();
                    }
                });
        });
        if let Some(next) = zoom {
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

fn button(ui: &mut Ui<'_>, name: &str, icon: IconName) -> bool {
    ui.button(name)
        .ghost()
        .icon(icon)
        .icon_only()
        .tooltip(name)
        .clicked()
}
