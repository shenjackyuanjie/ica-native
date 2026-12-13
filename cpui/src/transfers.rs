//! 文件收发与下载管理入口。

use crate::ica::BridgeEvent;
use crate::model::Chat;
use cpui::{AppControl, Ui};

#[derive(Default)]
pub struct Transfers;

impl Transfers {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {}

    pub fn reset(&mut self, _account: usize, _removed: bool) {}
}

pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}

pub fn show(_ui: &mut Ui<'_>, _chat: &mut Chat) {}
