//! 聊天记录列表共用的中键自动滚动手势。

use cpui::{CursorIcon, Response, Ui};

#[derive(Default)]
pub struct AutoScroll {
    center_y: Option<f32>,
}

impl AutoScroll {
    /// 按住中键时以按下的位置为基准滚动；返回用户是否正在向上滚动。
    pub fn update(&mut self, ui: &mut Ui<'_>, list: &Response) -> bool {
        if !ui.window_focused() || !ui.input().middle_down {
            self.center_y = None;
            return false;
        }
        let pointer = ui.input().pointer;
        if ui.input().middle_pressed {
            let rect = list.rect();
            self.center_y = pointer
                .filter(|&(x, y)| {
                    x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h
                })
                .map(|(_, y)| y);
        }
        let (Some(center_y), Some((_, y))) = (self.center_y, pointer) else {
            return false;
        };
        ui.set_cursor(CursorIcon::ResizeVertical);
        let distance = y - center_y;
        let magnitude = (distance.abs() - 8.0).max(0.0);
        if magnitude == 0.0 {
            ui.request_repaint();
            return false;
        }
        let speed = (magnitude * 0.18).min(36.0) * distance.signum();
        if let Some(metrics) = ui.scroll_metrics(list) {
            let offset = (metrics.offset + speed).clamp(0.0, metrics.max_offset());
            ui.set_scroll_offset(list, offset);
            ui.request_repaint();
        }
        speed < 0.0
    }
}
