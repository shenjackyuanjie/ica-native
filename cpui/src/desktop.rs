//! 桌面集成：托盘/系统通知、本地锁屏、缓存清理、关于与检查更新。

use crate::ica::BridgeEvent;
use crate::model::Chat;
use cpui::{AppControl, Ui};

use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Desktop {
    pub shake_until: Option<Instant>,
}

impl Desktop {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {}

    pub fn reset(&mut self, _account: usize, _removed: bool) {}

    pub fn trigger_shake(&mut self) {
        self.shake_until = Some(Instant::now() + Duration::from_millis(450));
    }

    pub fn shake_offset(&mut self, ui: &mut Ui<'_>, reduce_motion: bool) -> f32 {
        if reduce_motion {
            self.shake_until = None;
            return 0.0;
        }
        let Some(until) = self.shake_until else {
            return 0.0;
        };
        let now = Instant::now();
        if now >= until {
            self.shake_until = None;
            return 0.0;
        }
        ui.request_repaint_after(Duration::from_millis(24));
        let rem = until.saturating_duration_since(now).as_millis() as f32;
        (rem / 24.0).sin() * 6.0
    }
}

pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}

pub fn show(_ui: &mut Ui<'_>, _chat: &mut Chat) {}
