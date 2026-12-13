//! 语音录制、试听与解码播放入口。

use crate::ica::BridgeEvent;
use crate::model::Chat;
use cpui::{AppControl, Ui};

#[derive(Default)]
pub struct Voice;

impl Voice {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {}

    pub fn reset(&mut self, _account: usize, _removed: bool) {}
}

pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}

pub fn show(_ui: &mut Ui<'_>, _chat: &mut Chat) {}
