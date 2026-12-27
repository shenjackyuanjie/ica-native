//! 列表只为进入视口的图片请求和解码；限制解码尺寸和常驻缩略图的数量。

#[cfg(test)]
#[path = "tests/drag.rs"]
mod tests;

use crate::media::{Quality, Request, Thumbnails};
use cpui::{Bitmap, ClipboardImage, CursorIcon, IconName, Response, Ui};
use image::DynamicImage;

use crate::media::viewer::{Origin, Viewer, decode};
use crate::model::{Chat, Message, Picture};

const GRID_GAP: f32 = 5.0;
pub const MIN_TILE_WIDTH: f32 = 64.0;
pub const MIN_DOUBLE_GRID_WIDTH: f32 = 2.0 * MIN_TILE_WIDTH + GRID_GAP;

/// 本帧的图片请求：点按由用户触发，自动加载只补充真正画出来的槽位。
#[derive(Default)]
pub struct Requests {
    pub clicked: Option<(u64, usize)>,
    pub save_original: Option<(u64, usize)>,
    pub force_preview: Option<(u64, usize)>,
    pub auto: Vec<(u64, usize)>,
}

pub struct Photo<'a> {
    pub origin: Origin,
    pub messages: &'a [Message],
    pub quote_source: Option<&'a Message>,
    pub images: &'a mut Thumbnails,
    pub viewer: &'a mut Viewer,
    pub requests: &'a mut Requests,
    pub interactive: bool,
    /// 关闭后保留原有点按加载，不主动补图。
    pub auto: bool,
    /// 点击图片交给系统默认查看器，不开内置大图窗口。
    pub system_viewer: bool,
    pub allow_multiple_image_windows: bool,
    pub download_limit: u64,
}

impl Photo<'_> {
    /// 只以原消息槽位选一张；禁用自动加载时仅使用已可解码的图片。
    pub fn quote_image(
        &mut self,
        source: &Message,
        slots: impl Iterator<Item = usize>,
    ) -> Option<(usize, Bitmap)> {
        let mut may_request = self.auto;
        for slot in slots {
            let pic = &source.images[slot];
            if let Some(bytes) = pic.display_bytes() {
                if let Some(bitmap) = self.images.get(bytes) {
                    return Some((slot, bitmap));
                }
            } else if pic.remote.is_some()
                && pic.external.is_none()
                && std::mem::take(&mut may_request)
            {
                // 手动批准过的外链也只复用现有字节，不由引用重新触发外链请求。
                if auto_ready(pic) {
                    self.requests.auto.push((source.id, slot));
                    return None;
                }
                if pic.loading {
                    return None;
                }
                // 第一张待取的图失败或被淘汰后，只看其余槽位的缓存，不自动逐张试下载。
            }
        }
        None
    }

    pub fn show_quote(
        &mut self,
        ui: &mut Ui<'_>,
        source: &Message,
        slot: usize,
        image: &Bitmap,
        bounds: (f32, f32),
    ) -> Response {
        let (w, h) = fitted(image, bounds.0, bounds.1);
        let ((), target) = ui
            .column()
            .size(w, h)
            .rounded(4)
            .overflow_hidden()
            .children_with_response(|ui| {
                ui.image(image).size(w, h).alt("引用图片");
            });
        self.open_tile(ui, &target, source, slot);
        target
    }

    fn open_tile(&mut self, ui: &mut Ui<'_>, target: &Response, message: &Message, slot: usize) {
        if !self.interactive {
            return;
        }
        if target.hovered() {
            ui.set_cursor(CursorIcon::ZoomIn);
        }
        if target.clicked() {
            let origin = Origin {
                message: message.id,
                ..self.origin
            };
            if self.system_viewer {
                // 只有预览时登记原槽，由现有流程加载真正原图。
                crate::media::viewer::click_for_system_viewer(
                    ui,
                    self.viewer,
                    origin,
                    message,
                    slot,
                );
            } else {
                self.viewer.open(
                    ui,
                    crate::media::viewer::Open {
                        source: crate::media::viewer::Source::Chat,
                        origin,
                        message,
                        slot,
                    },
                    crate::media::viewer::room_pictures(self.messages),
                    self.allow_multiple_image_windows,
                );
            }
        }
    }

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
        let gap = GRID_GAP;
        let cols = match images.len() {
            1 => 1,
            _ if width < MIN_DOUBLE_GRID_WIDTH => 1,
            2 | 4 => 2,
            _ if width < 290.0 => 2,
            _ => 3,
        };
        let cell = ((width.min(420.0) + gap) / cols as f32 - gap).clamp(1.0, 320.0);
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
                            let limit_reason = pic
                                .image_limit
                                .filter(|failure| failure.blocks(self.download_limit));
                            // 占位阶段保持固定槽位，避免加载抖动；单图一旦有可显示的 bitmap，
                            // 无论本地、远程预览还是原图，都按真实宽高比收进宽度与 240 高上限。
                            let (w, h) = if images.len() == 1
                                && let Some(img) = &image
                            {
                                fitted(img, cell, 240.0)
                            } else {
                                (cell, (cell * 0.75).clamp(96.0, 210.0))
                            };
                            if let Some(image) = image {
                                let (iw, ih) = fitted(&image, w, h);
                                // 外层只负责列与行；背景和交互区域跟随实际图像。
                                ui.column().size(w, h).center().children(|ui| {
                                    let ((), photo) = tile(ui, iw, ih, |ui| {
                                        ui.stack().size(iw, ih).children(|ui| {
                                            ui.image(&image).size(iw, ih).alt(label(
                                                "消息图片",
                                                slot,
                                                count,
                                            ));
                                            if let Some(failure) = limit_reason {
                                                let reason = failure.message(ui);
                                                let theme = ui.theme();
                                                let local_preview = failure
                                                    == crate::media::ChatImageLimit::LocalPreview;
                                                ui.row()
                                                    .absolute()
                                                    .right(4)
                                                    .bottom(4)
                                                    .p(3)
                                                    .rounded_md()
                                                    .bg(theme.background)
                                                    .children(|ui| {
                                                        ui.icon(if local_preview {
                                                            IconName::Info
                                                        } else {
                                                            IconName::Warning
                                                        })
                                                        .size(14)
                                                        .text_color(if local_preview {
                                                            theme.muted_foreground
                                                        } else {
                                                            theme.danger
                                                        })
                                                        .aria_label(reason)
                                                        .tooltip(reason);
                                                    });
                                            }
                                        });
                                    });
                                    self.viewer.note_tile(&photo);
                                    #[cfg(any(windows, target_os = "macos"))]
                                    if self.interactive {
                                        drag_tile(
                                            ui,
                                            &photo,
                                            pic,
                                            crate::media::viewer::stage_image_file,
                                        );
                                    }
                                    self.open_tile(ui, &photo, message, slot);
                                    menu(ui, &photo, slot);
                                });
                            } else {
                                let (action, target) = tile(ui, w, h, |ui| {
                                    placeholder(
                                        ui,
                                        pic,
                                        w,
                                        slot,
                                        count,
                                        limit_reason,
                                        self.download_limit,
                                    )
                                });
                                match action.filter(|_| self.interactive) {
                                    Some(PlaceholderAction::Load) => {
                                        self.requests.clicked = Some((message.id, slot));
                                    }
                                    Some(PlaceholderAction::Save) => {
                                        self.requests.save_original = Some((message.id, slot));
                                    }
                                    Some(PlaceholderAction::Force) => {
                                        self.requests.force_preview = Some((message.id, slot));
                                    }
                                    None if self.auto && auto_ready(pic) => {
                                        self.requests.auto.push((message.id, slot));
                                    }
                                    None => {}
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

#[cfg(any(windows, target_os = "macos", test))]
pub fn drag_tile(
    ui: &mut Ui<'_>,
    target: &Response,
    pic: &Picture,
    stage: impl FnOnce(&[u8]) -> Result<std::path::PathBuf, &'static str>,
) {
    let Some(bytes) = pic.display_bytes() else {
        return;
    };
    let mut error = None;
    // 框架只在超过拖拽阈值后调用闭包，并吞掉本次点击；不会为普通点按写文件。
    ui.drag_out(target, || match stage(bytes) {
        Ok(path) => cpui::DragOut::files([path]),
        Err(reason) => {
            error = Some(reason);
            cpui::DragOut::default()
        }
    });
    if let Some(error) = error {
        tracing::warn!(%error, "聊天图片未能准备拖出副本");
        ui.toast(error).warning();
    }
}

/// 自动加载只补充还没有结果的远程图片。已加载的由绘制直接显示，不必再问加载器；
/// 加载中不重复提交；失败和已移出缓存的停在"重试加载"等用户点按，不会按帧反复请求。
pub fn auto_ready(pic: &Picture) -> bool {
    pic.remote.is_some()
        && !pic.loading
        && pic.error.is_none()
        && pic.image_limit.is_none()
        && pic.bytes.is_none()
        && (pic.preview.is_none() || pic.gif)
}

/// 自动补图与点按共用同一个加载器和 QQ 规格：用户关掉"优先加载缩略图"时取原图，
/// 否则取 720 预览；表情和 GIF 由加载器统一改成原图。名额已满、来源失效或账号
/// 不匹配时静默跳过，等这些槽位下次绘制再试，不占用提示条。
pub fn auto_load(chat: &mut Chat, room_index: usize, slots: &[(u64, usize)]) -> bool {
    let reading = chat.preferences.committed_reading();
    let quality = if reading.original_images {
        Quality::Original
    } else {
        Quality::Preview
    };
    if chat.is_demo() {
        let mut changed = false;
        for &(message, index) in slots {
            changed |= chat.load_demo_picture(
                room_index,
                Request {
                    message,
                    index,
                    quality,
                },
            );
        }
        return changed;
    }
    let (Some(bridge), Some(room)) = (&mut chat.bridge, chat.rooms.get_mut(room_index)) else {
        return false;
    };
    for &(message, index) in slots {
        let _ = bridge.load_picture_with_limit(
            room,
            Request {
                message,
                index,
                quality,
            },
            Some(reading),
            false,
        );
    }
    false
}

fn label(action: &str, slot: usize, count: usize) -> String {
    if count == 1 {
        action.to_owned()
    } else {
        format!("{action} {}/{count}", slot + 1)
    }
}

fn tile<R>(
    ui: &mut Ui<'_>,
    width: f32,
    height: f32,
    content: impl FnOnce(&mut Ui<'_>) -> R,
) -> (R, Response) {
    let bg = ui.theme().muted;
    ui.column()
        .size(width, height)
        .center()
        .rounded(8)
        .bg(bg)
        .overflow_hidden()
        .children_with_response(content)
}

enum PlaceholderAction {
    Load,
    Save,
    Force,
}

fn placeholder(
    ui: &mut Ui<'_>,
    pic: &Picture,
    width: f32,
    slot: usize,
    count: usize,
    limit_reason: Option<crate::media::ChatImageLimit>,
    download_limit: u64,
) -> Option<PlaceholderAction> {
    use crate::media::CHAT_IMAGE_BUFFER_BYTES;
    let known_large = pic
        .original_size
        .is_some_and(|bytes| bytes > download_limit.min(CHAT_IMAGE_BUFFER_BYTES as u64));
    if let Some(bytes) = pic
        .original_size
        .filter(|_| known_large || limit_reason.is_some())
    {
        let title = crate::app::i18n::text(ui).chat_image_original_file_size;
        ui.text(format!(
            "{title} {:.1} MiB",
            bytes as f64 / (1024.0 * 1024.0)
        ))
        .text_sm()
        .muted();
    }
    if pic.loading {
        ui.spinner();
        ui.text(match pic.load_stage {
            crate::model::PictureLoadStage::Decoding => "解码图片中",
            _ => "请求图片中",
        })
        .text_sm()
        .muted();
        return None;
    }
    if pic.remote.is_none() {
        ui.icon(IconName::FileImage);
        ui.text(pic.error.unwrap_or("图片无法显示"))
            .text_sm()
            .muted()
            .line_clamp(2);
        return None;
    }
    let can_force = can_force_preview(pic, download_limit);
    if let Some(failure) = limit_reason {
        let reason = failure.message(ui);
        ui.icon(IconName::Warning)
            .aria_label(reason)
            .tooltip(reason);
        ui.text(reason).text_sm().muted().line_clamp(3);
        if can_force && force_button(ui) {
            return Some(PlaceholderAction::Force);
        }
        if matches!(
            failure,
            crate::media::ChatImageLimit::PreviewMemory
                | crate::media::ChatImageLimit::DecodeBudget
                | crate::media::ChatImageLimit::OriginalNotPreviewable
                | crate::media::ChatImageLimit::ArchivedOriginal
        ) && crate::media::original_save::eligible(pic)
            && ui
                .button(crate::app::i18n::text(ui).chat_original_save_as)
                .small()
                .outline()
                .clicked()
        {
            return Some(PlaceholderAction::Save);
        }
        return None;
    }
    let (name, icon) = if pic.image_limit.is_some() {
        (
            crate::app::i18n::text(ui).chat_image_load_after_increase,
            IconName::Download,
        )
    } else if let Some(reason) = pic.error {
        ui.text(reason).text_sm().muted().line_clamp(2);
        ("重试加载", IconName::Refresh)
    } else {
        ("加载图片", IconName::Download)
    };
    if can_force && force_button(ui) {
        return Some(PlaceholderAction::Force);
    }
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
    button.clicked().then_some(PlaceholderAction::Load)
}

/// 聊天占位和独立看图窗只对同一范围的超限 QQ 原图提供显式强制显示。
pub fn can_force_preview(pic: &Picture, download_limit: u64) -> bool {
    use crate::media::{CHAT_IMAGE_BUFFER_BYTES, ChatImageLimit, Remote, large_preview};
    let limit_reason = pic
        .image_limit
        .filter(|failure| failure.blocks(download_limit));
    let known_large = pic
        .original_size
        .is_some_and(|bytes| bytes > download_limit.min(CHAT_IMAGE_BUFFER_BYTES as u64));
    !pic.loading
        && pic.bytes.is_none()
        && (known_large
            || matches!(
                limit_reason,
                Some(
                    ChatImageLimit::Configured(_)
                        | ChatImageLimit::PreviewMemory
                        | ChatImageLimit::DecodeBudget
                )
            ))
        && !matches!(
            limit_reason,
            Some(
                ChatImageLimit::OriginalNotPreviewable
                    | ChatImageLimit::LocalPreview
                    | ChatImageLimit::ArchivedOriginal
            )
        )
        && pic
            .original_size
            .is_none_or(|n| n <= large_preview::MAX_BYTES)
        && crate::media::original_save::eligible(pic)
        && pic.remote.as_ref().is_some_and(Remote::stream_save_allowed)
}

pub fn force_button(ui: &mut Ui<'_>) -> bool {
    let tr = crate::app::i18n::text(ui);
    ui.button(tr.chat_force_preview)
        .small()
        .outline()
        .tooltip(tr.chat_force_preview_hint)
        .clicked()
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
