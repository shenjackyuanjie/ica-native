//! 桌面集成：托盘/系统通知、本地锁屏、缓存清理、关于与检查更新。

use crate::ica::BridgeEvent;
use crate::model::Chat;
use cpui::{AppControl, Ui};

#[derive(Default)]
pub struct Desktop;

impl Desktop {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {}

    pub fn reset(&mut self, _account: usize, _removed: bool) {}
}

pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}

pub fn show(_ui: &mut Ui<'_>, _chat: &mut Chat) {}
