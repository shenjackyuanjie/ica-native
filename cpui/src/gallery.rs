//! 会话相册：按当前会话汇总图片与媒体，提供分类、月份与定位跳转。

use crate::ica::BridgeEvent;
use crate::model::Chat;
use cpui::{AppControl, Ui};

#[derive(Default)]
pub struct Gallery;

impl Gallery {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {}

    pub fn reset(&mut self, _account: usize, _removed: bool) {}
}

pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}

pub fn show(_ui: &mut Ui<'_>, _chat: &mut Chat) {}
