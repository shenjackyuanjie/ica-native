//! 查看器窗口状态、缩放手势、工具条与翻页。

use std::time::Duration;

use cpui::{
    ClipboardImage, CursorIcon, FileDialog, FileDialogOutcome, IconName, Key, Shortcut, Ui,
};

use crate::chat::history::{can_force_preview, force_button};
use crate::media::motion::Motion;
use crate::media::viewer::archived;
use crate::media::viewer::opened::{Opened, Swipe};
use crate::media::viewer::rotation::Rotation;
use crate::media::viewer::{
    BAR, Origin, Source,
    placement::{MIN_HEIGHT, MIN_WIDTH},
    source_url,
    zoom::{Request as ZoomRequest, Zoom},
};
use crate::model::Room;
use ica_config::cpui::ViewerWindow;

#[derive(Default)]
pub struct ImageWindow {
    swipe: Swipe,
    pub opened: Option<Opened>,
    pub source: Source,
    paused_at: Option<Duration>,
    offset: Duration,
    // 自动适配或用户显式倍率；位移相对视口中心。
    zoom: Zoom,
    rotation: Rotation,
    shift: (f32, f32),
    drag: Option<(f32, f32)>,
    pending_save: bool,
    save_sequence: u64,
    pub request_save: Option<&'static str>,
    pub request_original: bool,
    pub force_preview: bool,
    pub request_archived_system: bool,
    pub request_save_original: bool,
    pub archived: archived::View,
    // 定位要改动会话与历史锚点，只在这里记意图，交给持有 Chat 的调用方执行。
    pub locate: bool,
    // 独立窗口的正常尺寸与最大化状态；换图或翻页时保留，关闭后留给下次打开。
    window_state: ViewerWindow,
    // 只保存窗口实际绘制过的几何，不让创建失败或账号重建后的空状态写盘。
    window_observed: bool,
    pub closing: bool,
}

impl ImageWindow {
    pub fn new(geometry: ViewerWindow) -> Self {
        Self {
            window_state: geometry,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub fn window_state(&self) -> ViewerWindow {
        self.window_state
    }

    /// 记录这一帧看到的正常尺寸或最大化状态。最大化帧只更新标志，不能覆盖正常尺寸。
    pub fn remember_window(&mut self, width: f32, height: f32, maximized: bool) {
        if maximized {
            self.window_state.maximized = true;
            self.window_observed = true;
            return;
        }
        if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
            self.window_state.width = width.max(MIN_WIDTH);
            self.window_state.height = height.max(MIN_HEIGHT);
            self.window_state.maximized = false;
            self.window_observed = true;
        }
    }

    pub fn observe_window(&mut self, ui: &Ui<'_>) {
        let (width, height) = ui.window_size();
        // 布局尺寸还除过界面缩放，Options::size 则使用原生窗口逻辑单位。
        let zoom = ui.zoom();
        self.remember_window(width * zoom, height * zoom, ui.window_maximized());
    }

    pub fn take_geometry(&mut self) -> Option<ViewerWindow> {
        std::mem::take(&mut self.window_observed).then_some(self.window_state)
    }

    pub fn choose_save(&mut self, ui: &mut Ui<'_>, filename: String) {
        self.pending_save = true;
        // 切图前的文件对话框结果不得被下一张图消费。
        self.save_sequence = self.save_sequence.wrapping_add(1);
        ui.show_file_dialog(
            ("viewer-save-image", self.save_sequence),
            FileDialog::save_file()
                .title("保存图片")
                .file_name(filename),
        );
    }

    pub fn replace(&mut self, source: Source, opened: Option<Opened>) {
        *self = Self {
            request_original: opened.as_ref().is_some_and(|image| image.preview.is_some()),
            source,
            opened,
            window_state: self.window_state,
            window_observed: self.window_observed,
            save_sequence: self.save_sequence,
            ..Self::default()
        };
    }

    /// `reading` 允许界面预览未应用的设置，网络限额必须来自已应用的设置。
    pub fn show(
        &mut self,
        ui: &mut Ui<'_>,
        rooms: &[Room],
        motion: &mut Motion,
        reading: crate::preferences::Reading,
        download_limit: u64,
    ) {
        if self.closing || ui.key_pressed(Key::Escape) {
            self.closing = true;
            ui.close_window();
            return;
        }
        if self.archived.poll() {
            self.zoom.fit();
            self.shift = (0.0, 0.0);
        }
        let Some(opened) = &self.opened else {
            ui.column().fill().center().gap(16).children(|ui| {
                ui.text("图片已损坏、格式不受支持或超过大小限制");
                if ui.button("关闭").clicked() {
                    self.closing = true;
                    ui.close_window();
                }
            });
            return;
        };
        if self.pending_save {
            match ui.file_dialog_outcome(("viewer-save-image", self.save_sequence)) {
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
            let (bitmap, delay) = motion.frame(ui, &bytes, playhead)?;
            if self.paused_at.is_none() {
                ui.request_repaint_after(delay);
            }
            Some(bitmap)
        });
        // 动画帧可能为节省缓存缩小；缩放与尺寸提示始终以原始画布为准。
        let canvas = self.archived.bitmap().unwrap_or(&opened.bitmap);
        let (iw, ih) = self.rotation.display_size(canvas.size());
        let original_bitmap = self
            .archived
            .bitmap()
            .or(animated.as_ref())
            .unwrap_or(&opened.bitmap);
        let bitmap = self.rotation.display(original_bitmap);
        let tr = crate::app::i18n::text(ui);
        let mut turn = None;
        let mut switch = None;
        let mut swipe = 0.0;
        let (w, h) = ui.window_size();
        let compact = w < 580.0;
        let button = |ui: &mut Ui<'_>, label, icon| {
            let b = ui
                .button(label)
                .ghost()
                .icon(icon)
                .icon_only()
                .tooltip(label);
            (if compact { b.small() } else { b }).clicked()
        };
        let h = (h - BAR).max(1.0);
        let fit = (w.max(1.0) / iw as f32).min(h / ih as f32).min(1.0);
        let scale = self.zoom.scale(fit);
        let (pw, ph) = (iw as f32 * scale, ih as f32 * scale);
        // 小图也可从居中位置自由移开；越界的部分由画布裁剪，不限制平移范围。
        let (x, y) = ((w - pw) * 0.5 + self.shift.0, (h - ph) * 0.5 + self.shift.1);
        let mut zoom: Option<ZoomRequest> = None;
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
            if stage.pressed() {
                ui.set_cursor(CursorIcon::Grabbing);
            } else if stage.hovered() {
                ui.set_cursor(CursorIcon::Grab);
            }
            if !reading.disable_gestures
                && let Some(pinch) = ui.pinch_on(&stage)
            {
                zoom = Some(ZoomRequest::Scale(scale * pinch.factor));
                cursor = pinch.center;
            } else if stage.hovered() && ui.input().scroll_x.abs() > ui.input().scroll.abs() {
                if !reading.disable_gestures && !reading.single_image && !stage.pressed() {
                    swipe = self.swipe.step(now, ui.input().scroll_x);
                }
            } else if stage.hovered() && ui.input().scroll != 0.0 {
                zoom = Some(ZoomRequest::Scale(
                    scale * (-ui.input().scroll / 400.0).exp(),
                ));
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
                .gap(if compact { 2 } else { 6 })
                .px(if compact { 6 } else { 12 })
                .children(|ui| {
                    if !compact {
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
                        zoom = Some(ZoomRequest::Scale(scale / 1.25));
                    }
                    if ui
                        .button(format_args!("{:.0}%", scale * 100.0))
                        .ghost()
                        .w(if compact { 48 } else { 72 })
                        .tooltip("原始大小")
                        .clicked()
                    {
                        zoom = Some(ZoomRequest::Scale(1.0));
                    }
                    if button(ui, "放大", IconName::ZoomIn) {
                        zoom = Some(ZoomRequest::Scale(scale * 1.25));
                    }
                    if button(ui, "适应窗口", IconName::Expand) {
                        zoom = Some(ZoomRequest::Fit);
                    } else if stage.double_clicked() {
                        // 双击在自动适配与显式细节倍率间切换；已经显式选定 100% 或更小倍率时，
                        // 双击回自动适应，而不是把当帧数值误判成自动。
                        zoom = Some(if self.zoom.is_auto() {
                            ZoomRequest::Scale(1.0_f32.max(fit * 2.0))
                        } else {
                            ZoomRequest::Fit
                        });
                    }
                    for (clockwise, glyph, label) in [
                        (false, "↺", tr.viewer_rotate_left),
                        (true, "↻", tr.viewer_rotate_right),
                    ] {
                        if ui
                            .button(glyph)
                            .ghost()
                            .small()
                            .w(28)
                            .aria_label(label)
                            .tooltip(label)
                            .clicked()
                        {
                            turn = Some(clockwise);
                        }
                    }
                    ui.spacer();
                    if let Some(preview) = &opened.preview {
                        let cached = self.source.uses_chat() && preview.cached();
                        let requested = if cached {
                            self.archived.controls(ui)
                        } else {
                            if self.source.uses_chat()
                                && preview
                                    .picture(rooms, opened.origin, opened.slot)
                                    .is_some_and(|pic| can_force_preview(pic, download_limit))
                                && force_button(ui)
                            {
                                self.force_preview = true;
                            }
                            preview.controls(ui, download_limit)
                        };
                        if requested {
                            self.request_original = true;
                        }
                        if cached && button(ui, "用系统查看器打开原图", IconName::ExternalLink)
                        {
                            self.request_archived_system = true;
                        }
                        if self.source.uses_chat()
                            && preview.can_save_original()
                            && ui
                                .button(crate::app::i18n::text(ui).chat_original_save_as)
                                .small()
                                .clicked()
                        {
                            self.request_save_original = true;
                        }
                    } else {
                        if (button(ui, "复制图片", IconName::Copy)
                            || ui.shortcut_pressed(Shortcut::command('c')))
                            && let Some(image) = ClipboardImage::from_bitmap(original_bitmap)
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
                            self.request_save = Some(ext);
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
                    if !matches!(self.source, Source::Forward(_))
                        && button(ui, "在聊天中定位", IconName::Search)
                    {
                        self.locate = true;
                    }
                    if button(ui, "关闭", IconName::Close) {
                        self.closing = true;
                        ui.close_window();
                    }
                });
            if !reading.single_image {
                switch = opened.navigation(ui, swipe, reading.loop_images);
            }
        });
        if self.closing {
            return;
        }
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
                let swipe = std::mem::take(&mut self.swipe);
                self.replace(self.source, Some(next));
                self.swipe = swipe;
                self.request_original = false;
                ui.request_repaint();
            } else {
                ui.toast("此图片暂时无法显示");
            }
        } else if let Some(clockwise) = turn {
            self.rotation.turn(clockwise);
            // 保留显式倍率，自动适配则按新的宽高计算；把图像中心移回视口中心。
            self.shift = (0.0, 0.0);
            ui.request_repaint();
        } else if let Some(request) = zoom {
            match request {
                ZoomRequest::Fit => {
                    self.zoom.fit();
                    self.shift = (0.0, 0.0);
                }
                ZoomRequest::Scale(target) => {
                    let next = self.zoom.set(target, fit);
                    // 以鼠标或捏合中心为缩放原点，避免放大后丢失正在看的细节。
                    self.shift.0 +=
                        (cursor.0 - x) * (1.0 - next / scale) + (next - scale) * iw as f32 * 0.5;
                    self.shift.1 +=
                        (cursor.1 - y) * (1.0 - next / scale) + (next - scale) * ih as f32 * 0.5;
                }
            }
            ui.request_repaint();
        }
    }
}
