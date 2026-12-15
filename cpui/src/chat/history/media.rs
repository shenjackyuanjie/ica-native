//! 列表只为进入视口的图片请求和解码；限制解码尺寸和常驻缩略图的数量。

use crate::media::{Quality, Request, Thumbnails};
use cpui::{Bitmap, ClipboardImage, CursorIcon, IconName, Response, Ui};
use image::DynamicImage;

use crate::media::viewer::{Origin, Viewer, decode};
use crate::model::{Chat, Message, Picture};

/// 本帧的图片请求：点按由用户触发，自动加载只补充真正画出来的槽位。
#[derive(Default)]
pub struct Requests {
    pub clicked: Option<(u64, usize)>,
    pub auto: Vec<(u64, usize)>,
}

pub struct Photo<'a> {
    pub origin: Origin,
    pub messages: &'a [Message],
    pub images: &'a mut Thumbnails,
    pub viewer: &'a mut Viewer,
    pub requests: &'a mut Requests,
    /// 关闭后保留原有点按加载，不主动补图。
    pub auto: bool,
    /// 点击图片交给系统默认查看器，不开内置大图窗口。
    pub system_viewer: bool,
}

impl Photo<'_> {
    pub fn show(
        &mut self,
        ui: &mut Ui<'_>,
        message: &Message,
        width: f32,
        single: Option<usize>,
        mut menu: impl FnMut(&mut Ui<'_>, &Response, usize),
    ) {
        let count = message.images.len();
        if count == 0 {
            return;
        }
        // 混排只绘制本段的单张，查看器、右键和请求仍使用原始槽位。
        let images = match single {
            Some(slot) => &message.images[slot..=slot],
            None => &message.images,
        };
        let cols = match images.len() {
            1 => 1,
            2 | 4 => 2,
            _ if width < 290.0 => 2,
            _ => 3,
        };
        let gap = 5.0;
        let cell = ((width.min(420.0) + gap) / cols as f32 - gap).min(320.0);
        ui.column().gap(gap).children(|ui| {
            for (row, pics) in images.chunks(cols).enumerate() {
                ui.row().gap(gap).children(|ui| {
                    for (col, pic) in pics.iter().enumerate() {
                        let slot = single.unwrap_or(row * cols + col);
                        ui.key(slot, |ui| {
                            let image = pic.display_bytes().and_then(|b| {
                                self.viewer.frame(ui, b).or_else(|| self.images.get(b))
                            });
                            let has_image = image.is_some();
                            // 占位阶段保持固定槽位，避免加载抖动；单图一旦有可显示的 bitmap，
                            // 无论本地、远程预览还是原图，都按真实宽高比收进宽度与 240 高上限。
                            let (w, h) = if images.len() == 1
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
                                let ((), photo) = tile.children_with_response(|ui| {
                                    ui.image(&image).size(iw, ih).alt(label(
                                        "消息图片",
                                        slot,
                                        count,
                                    ));
                                });
                                self.viewer.note_tile(&photo);
                                if photo.hovered() {
                                    ui.set_cursor(CursorIcon::ZoomIn);
                                }
                                if photo.clicked() {
                                    if self.system_viewer {
                                        // 只认真实原图字节；远程图仅有预览时登记来源键，稍后按原图加载。
                                        crate::media::viewer::click_for_system_viewer(
                                            ui,
                                            self.viewer,
                                            self.origin,
                                            message,
                                            slot,
                                        );
                                    } else {
                                        self.viewer.open(
                                            ui,
                                            self.origin,
                                            message,
                                            slot,
                                            crate::media::viewer::room_pictures(self.messages),
                                        );
                                    }
                                }
                                menu(ui, &photo, slot);
                            } else {
                                let (clicked, target) = tile.children_with_response(|ui| {
                                    placeholder(ui, pic, w, slot, count)
                                });
                                if clicked {
                                    self.requests.clicked = Some((message.id, slot));
                                } else if self.auto && auto_ready(pic) {
                                    self.requests.auto.push((message.id, slot));
                                }
                                menu(ui, &target, slot);
                            }
                            // GIF 预览先显示静帧，识别后再补拉原图；图片已有预览时也继续自动升级。
                            if has_image && self.auto && auto_ready(pic) {
                                self.requests.auto.push((message.id, slot));
                            }
                        });
                    }
                });
            }
        });
    }
}

/// 自动加载只补充还没有结果的远程图片。已加载的由绘制直接显示，不必再问加载器；
/// 加载中不重复提交；失败和已移出缓存的停在"重试加载"等用户点按，不会按帧反复请求。
pub fn auto_ready(pic: &Picture) -> bool {
    pic.remote.is_some()
        && !pic.loading
        && pic.error.is_none()
        && pic.bytes.is_none()
        && (pic.preview.is_none() || pic.gif)
}

/// 自动补图与点按共用同一个加载器和 QQ 规格：用户关掉"优先加载缩略图"时取原图，
/// 否则取 720 预览；表情和 GIF 由加载器统一改成原图。名额已满、来源失效或账号
/// 不匹配时静默跳过，等这些槽位下次绘制再试，不占用提示条。
pub fn auto_load(chat: &mut Chat, room_index: usize, slots: &[(u64, usize)]) {
    let quality = if chat.preferences.committed_reading().original_images {
        Quality::Original
    } else {
        Quality::Preview
    };
    let (Some(bridge), Some(room)) = (&mut chat.bridge, chat.rooms.get_mut(room_index)) else {
        return;
    };
    for &(message, index) in slots {
        let _ = bridge.load_picture(
            room,
            Request {
                message,
                index,
                quality,
            },
        );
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
        ui.text(reason).text_sm().muted().line_clamp(2);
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
