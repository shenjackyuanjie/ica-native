//! 查看器窗口的正常尺寸、最大化状态与打开位置；不把最大化帧当作正常尺寸。

#[cfg(test)]
#[path = "tests/window.rs"]
mod tests;

use cpui::{Options, Rect, Ui};
use ica_config::cpui::ViewerWindow;

pub const DEFAULT_WIDTH: f32 = 860.0;
pub const DEFAULT_HEIGHT: f32 = 640.0;
pub const MIN_WIDTH: f32 = 400.0;
pub const MIN_HEIGHT: f32 = 250.0;

/// 缺失、非有限或过小的尺寸回到可用值，避免坏配置生成不可见窗口。
pub fn sanitize(window: ViewerWindow) -> ViewerWindow {
    let width = if window.width.is_finite() && window.width > 0.0 {
        window.width.max(MIN_WIDTH)
    } else {
        DEFAULT_WIDTH
    };
    let height = if window.height.is_finite() && window.height > 0.0 {
        window.height.max(MIN_HEIGHT)
    } else {
        DEFAULT_HEIGHT
    };
    ViewerWindow {
        width,
        height,
        maximized: window.maximized,
    }
}

fn usable(area: Rect) -> Option<Rect> {
    (area.x.is_finite()
        && area.y.is_finite()
        && area.w.is_finite()
        && area.h.is_finite()
        && area.w > 0.0
        && area.h > 0.0)
        .then_some(area)
}

/// 将正常尺寸收进目标显示器的可用工作区；小于最小尺寸的屏幕仍优先保留最低可用窗口。
pub fn fit_to_work_area(window: ViewerWindow, work_area: Option<Rect>) -> ViewerWindow {
    let window = sanitize(window);
    let Some(area) = work_area.and_then(usable) else {
        return window;
    };
    ViewerWindow {
        width: window.width.min(area.w.max(MIN_WIDTH)),
        height: window.height.min(area.h.max(MIN_HEIGHT)),
        maximized: window.maximized,
    }
}

/// 返回收口后的正常尺寸和左上角位置；没有显示器信息时交给 CPUI 的原生居中。
pub fn place(window: ViewerWindow, work_area: Option<Rect>) -> (ViewerWindow, Option<(f32, f32)>) {
    let window = fit_to_work_area(window, work_area);
    let position = work_area.and_then(usable).map(|area| {
        let x = area.x + (area.w - window.width).max(0.0) * 0.5;
        let y = area.y + (area.h - window.height).max(0.0) * 0.5;
        (x, y)
    });
    (window, position)
}

pub fn options(ui: &Ui<'_>, window: ViewerWindow, position: Option<(f32, f32)>) -> Options {
    let mut options = Options::new("图片查看")
        .size(window.width, window.height)
        .min_size(MIN_WIDTH, MIN_HEIGHT)
        .locale(ui.locale());
    options.icon = crate::app::startup::icon();
    options = match position {
        Some((x, y)) => options.position(x, y),
        None => options.centered(),
    };
    options.maximized(window.maximized)
}
