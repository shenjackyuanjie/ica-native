//! 独立图片窗口的路由、复用策略和生命周期。

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use cpui::{AppControl, Bitmap, Rect, Response, Ui, Window};
use ica_config::cpui::ViewerWindow;

use crate::media::motion::Motion;
use crate::model::{Message, Picture, Room};
use crate::preferences::{Preferences, Reading};

use super::{Origin, Source, SystemOriginal, opened::Opened, placement, state::ImageWindow};

// 账号重建会替换 Viewer；旧原生窗口的关闭命令不应命中随后创建的窗口。
static NEXT_WINDOW: AtomicU64 = AtomicU64::new(1);

pub struct Open<'a> {
    pub source: Source,
    pub origin: Origin,
    pub message: &'a Message,
    pub slot: usize,
}

#[derive(Default)]
pub struct Viewer {
    // 按入口点击从早到晚排列；最后一个未关闭窗口是单窗模式的复用目标。
    windows: Vec<(Window, ImageWindow)>,
    default_geometry: ViewerWindow,
    main_work_area: Option<Rect>,
    motion: Motion,
    tile_delay: Option<Duration>,
    animated_tiles: Vec<(Rect, Duration)>,
    // 系统查看器等待真正原图的待办由所有窗口共享，不属于某个内置视口。
    pub system_open: Option<SystemOriginal>,
}

impl Viewer {
    pub fn restore_window(&mut self, geometry: Option<ViewerWindow>) {
        self.default_geometry = placement::sanitize(geometry.unwrap_or_default());
    }

    #[cfg(test)]
    pub fn default_geometry(&self) -> ViewerWindow {
        self.default_geometry
    }

    #[cfg(test)]
    pub fn latest(&self) -> Option<(Window, &ImageWindow)> {
        self.windows
            .iter()
            .rfind(|(_, image)| !image.closing)
            .map(|(window, image)| (*window, image))
    }

    pub fn get(&self, window: Window) -> Option<&ImageWindow> {
        self.windows
            .iter()
            .find_map(|(id, image)| (*id == window).then_some(image))
    }

    pub fn get_mut(&mut self, window: Window) -> Option<&mut ImageWindow> {
        self.windows
            .iter_mut()
            .find_map(|(id, image)| (*id == window).then_some(image))
    }

    /// 从独立聊天窗点图，也沿用主窗最近一次采样到的显示器工作区。
    pub fn remember_main_work_area(&mut self, work_area: Option<Rect>) {
        self.main_work_area = work_area;
    }

    pub fn open<'a>(
        &mut self,
        ui: &mut Ui<'_>,
        target: Open<'_>,
        items: impl Iterator<Item = (u64, usize, &'a Picture)>,
        allow_multiple: bool,
    ) {
        let Open {
            source,
            origin,
            message,
            slot,
        } = target;
        let Some(picture) = message
            .images
            .get(slot)
            .filter(|_| !message.hidden && !message.system)
        else {
            return;
        };
        // 保持既有行为：新的内置看图点击取消尚未交给系统查看器的旧请求。
        self.system_open = None;
        let existing = self.windows.iter().rposition(|(_, image)| {
            !image.closing
                && image.source == source
                && image.opened.as_ref().is_some_and(|opened| {
                    opened.origin == origin
                        && opened.slot == slot
                        && opened.matches_picture(picture)
                })
        });
        let reuse = if allow_multiple {
            existing
        } else {
            existing.or_else(|| self.windows.iter().rposition(|(_, image)| !image.closing))
        };
        let (window, mut image) = reuse.map_or_else(
            || {
                let id = NEXT_WINDOW.fetch_add(1, Ordering::Relaxed);
                (
                    Window::named(("image-viewer", id)),
                    ImageWindow::new(self.default_geometry),
                )
            },
            |index| self.windows.remove(index),
        );
        if existing.is_none() {
            let opened = Opened::new(origin, message, slot).map(|mut opened| {
                opened.loaded = Opened::pages(opened.sticker, items).collect();
                if !opened.locate() {
                    opened.loaded.clear();
                }
                opened
            });
            image.replace(source, opened);
            if reuse.is_some() {
                // 聚焦本身不保证重绘：换图即主动叫醒 CPUI，包括目标当前已在前台的情况。
                ui.waker().wake();
            }
        }
        self.windows.push((window, image));

        // CPUI 对已有 ID 只显示并聚焦，不重设尺寸、位置或最大化状态。
        let work_area = self
            .main_work_area
            .or_else(|| ui.window_monitor().map(|monitor| monitor.work_area));
        let (geometry, position) = placement::place(self.default_geometry, work_area);
        ui.open_window(window, placement::options(ui, geometry, position));
    }

    pub fn observe_window(&mut self, ui: &Ui<'_>) {
        if let Some(image) = self.get_mut(ui.window()).filter(|image| !image.closing) {
            image.observe_window(ui);
        }
    }

    fn save_geometry(&mut self, geometry: ViewerWindow, preferences: &mut Preferences) {
        self.restore_window(Some(geometry));
        if let Err(error) = preferences.save_viewer_window(self.default_geometry) {
            tracing::warn!(%error, "看图窗口大小未能写入配置，仅保留本次运行");
        }
    }

    /// 正常关闭只保存该窗的几何，不改变任何其他窗口的状态。
    pub fn close(&mut self, window: Window, preferences: &mut Preferences) {
        if let Some(image) = self.get_mut(window) {
            image.closing = true;
            image.opened = None;
            image.archived = Default::default();
            if let Some(geometry) = image.take_geometry() {
                self.save_geometry(geometry, preferences);
            }
        }
    }

    /// 退出或重建账号时，选最近使用且实际绘制过的窗口留作下一次默认大小。
    pub fn persist_observed_window(&mut self, preferences: &mut Preferences) {
        if let Some(geometry) = self
            .windows
            .iter_mut()
            .rev()
            .find_map(|(_, image)| image.take_geometry())
        {
            self.save_geometry(geometry, preferences);
        }
    }

    pub fn update(&mut self, app: &AppControl<'_>, preferences: &mut Preferences) {
        self.motion.collect();
        let mut geometry = None;
        self.windows.retain_mut(|(window, image)| {
            if app.windows().contains(window) {
                true
            } else {
                geometry = image.take_geometry().or(geometry);
                false
            }
        });
        if let Some(geometry) = geometry {
            self.save_geometry(geometry, preferences);
        }
    }

    /// 只重新校验收到潜在变更的来源（None 表示无关）；先丢弃旧位图，再关闭对应窗口。
    pub fn sync<'a>(
        &mut self,
        app: &mut AppControl<'_>,
        mut rooms: impl FnMut(Source) -> Option<&'a [Room]>,
    ) {
        for (window, image) in &mut self.windows {
            if !image.closing
                && let Some(rooms) = rooms(image.source)
                && (rooms.is_empty()
                    || image
                        .opened
                        .as_mut()
                        .is_some_and(|opened| !opened.refresh(rooms)))
            {
                image.opened = None;
                image.archived = Default::default();
                image.closing = true;
                app.close_window(*window);
            }
        }
    }

    pub fn draw(
        &mut self,
        window: Window,
        ui: &mut Ui<'_>,
        rooms: &[Room],
        reading: Reading,
        download_limit: u64,
    ) {
        if let Some((_, image)) = self.windows.iter_mut().find(|(id, _)| *id == window) {
            image.show(ui, rooms, &mut self.motion, reading, download_limit);
        }
    }

    /// 虚拟列表也会预构建相邻行，先取帧，等可见范围确定后再统一调度。
    pub fn frame(&mut self, ui: &mut Ui<'_>, bytes: &Arc<[u8]>) -> Option<Bitmap> {
        let frame = self.motion.frame(ui, bytes, ui.elapsed());
        self.tile_delay = frame.as_ref().map(|(_, delay)| *delay);
        frame.map(|(image, _)| image)
    }

    pub fn note_tile(&mut self, photo: &Response) {
        if let Some(delay) = self.tile_delay.take() {
            self.animated_tiles.push((photo.rect(), delay));
        }
    }

    pub fn finish_list(&mut self, ui: &mut Ui<'_>, list: &Response) {
        if let Some(delay) = self.visible_delay(list.rect()) {
            ui.request_repaint_after(delay);
        }
    }

    fn visible_delay(&mut self, viewport: Rect) -> Option<Duration> {
        self.tile_delay = None;
        self.animated_tiles
            .drain(..)
            .filter_map(|(rect, delay)| {
                let overlap = rect.intersect(viewport);
                (overlap.w > 0.0 && overlap.h > 0.0).then_some(delay)
            })
            .min()
    }
}
