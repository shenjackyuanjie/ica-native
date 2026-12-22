//! 会话相册窗口的视图层：筛选工具条、媒体网格、预览与批量保存。

pub mod filter;
pub mod grid;
pub mod preview;
pub mod save;

use std::collections::BTreeSet;

use crate::app::windows;
use crate::media::gallery::{Entry, collect_entries};
use crate::model::Chat;
use cpui::{Shortcut, Ui};

pub const DIALOG: &str = "ica-room-gallery";

/// 窗口闭包期间只记录意图，闭包结束后统一执行。
#[derive(Default)]
pub struct Intents {
    pub close: bool,
    pub fetch_more: bool,
    pub jump_local: Option<u64>,
    pub jump_remote: Option<String>,
    pub open_viewer: Option<usize>,
    pub load_pic: Option<usize>,
    pub auto: Vec<usize>,
    pub refresh: bool,
    pub trigger_batch_save: bool,
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(index) = prepare(ui, chat) else {
        return;
    };
    save::take_pending(ui, chat, index);
    let (visible, months) = entries(chat, index);
    let mut intents = Intents::default();
    dialog(ui, chat, index, &visible, &months, &mut intents);
    apply(ui, chat, index, &visible, &intents);
}

/// 快捷键与窗口归属检查；不在本会话的窗口不开同一扇相册。
fn prepare(ui: &mut Ui<'_>, chat: &mut Chat) -> Option<usize> {
    let index = windows::index(chat, ui.window())?;
    if ui.shortcut_pressed(Shortcut::command('g').shift()) {
        crate::media::gallery::open(chat, index);
    }
    let key = (
        chat.rooms[index].account,
        chat.rooms[index].id,
        chat.rooms[index].remote_id,
    );
    if chat.gallery.open && chat.gallery.owner != Some(key) {
        return None;
    }
    if std::mem::take(&mut chat.gallery.opening) {
        ui.open_dialog(DIALOG);
    }
    if !chat.gallery.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return None;
    }
    Some(index)
}

/// 汇总当前会话条目、月份列表与筛选后的可见条目。
fn entries(chat: &mut Chat, index: usize) -> (Vec<Entry>, Vec<String>) {
    let entries = collect_entries(&chat.rooms[index], &chat.gallery.remote.messages);
    let mut months = BTreeSet::new();
    for entry in &entries {
        months.insert(entry.month.clone());
    }
    let month_list: Vec<String> = months.into_iter().rev().collect();
    if let Some(month) = &chat.gallery.month
        && !month_list.contains(month)
    {
        chat.gallery.month = None;
    }
    let category = chat.gallery.category;
    let month = chat.gallery.month.clone();
    let visible = entries
        .into_iter()
        .filter(|entry| entry.matches(category, month.as_deref()))
        .collect();
    (visible, month_list)
}

fn dialog(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    visible: &[Entry],
    months: &[String],
    intents: &mut Intents,
) {
    let room_name = chat.rooms[index].name.clone();
    let height = (ui.window_size().1 - 140.0).clamp(320.0, 600.0);
    ui.dialog(DIALOG)
        .title(format!("会话相册 · {room_name}"))
        .children(|ui| {
            ui.column().w_fill().h(height).gap(10).children(|ui| {
                body(ui, chat, visible, months, intents);
            });
        });
}

fn body(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    visible: &[Entry],
    months: &[String],
    intents: &mut Intents,
) {
    let online = chat.bridge.is_some();
    filter::categories(ui, chat);
    filter::actions(ui, chat, online, intents);
    if !months.is_empty() {
        filter::months(ui, chat, months);
    }
    filter::summary(ui, chat, visible.len());
    grid::show(ui, chat, visible, online, intents);
}

/// 弹窗关闭后统一落地：只有这里会改动会话、窗口和查看器状态。
fn apply(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, visible: &[Entry], intents: &Intents) {
    preview::open_viewer(ui, chat, index, visible, intents);
    preview::load_picture(ui, chat, index, visible, intents);
    if intents.trigger_batch_save {
        save::trigger(ui, chat, index);
    }
    if intents.refresh {
        chat.gallery.clear_remote();
    }
    if intents.fetch_more || intents.refresh {
        crate::media::gallery::request_more(chat, index);
    }
    let room_id = chat.rooms[index].id;
    let mut close = intents.close;
    if let Some(id) = intents.jump_local {
        chat.history.jump_to_message(room_id, id);
        close = true;
    } else if let Some(remote_id) = &intents.jump_remote {
        crate::chat::lookup::jump_remote(chat, index, remote_id.clone());
        close = true;
    }
    if close || !ui.is_dialog_open(DIALOG) {
        chat.gallery.open = false;
        chat.gallery.confirm = None;
        chat.gallery.pending = None;
        chat.gallery.remote_loading = false;
        ui.close_dialog(DIALOG);
    }
}
