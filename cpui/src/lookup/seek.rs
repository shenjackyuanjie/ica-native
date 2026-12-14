//! 定位只推进当前窗口的当前会话。默认每五页暂停，可切为连续定位，未取得更早的游标时不重试。

use crate::model::{Chat, Room};
use cpui::Ui;

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Unread { count: usize, last: Option<u64> },
    Local(u64),
    Remote(String),
}

impl Target {
    fn position(&mut self, room: &Room) -> Option<usize> {
        match self {
            Self::Unread { count, last } => {
                let tail = *last.get_or_insert(room.messages.last()?.id);
                let end = room.messages.iter().rposition(|m| m.id == tail)?;
                (end + 1).checked_sub(*count)
            }
            Self::Local(id) => room
                .messages
                .iter()
                .position(|m| m.id == *id && !m.system && !m.hidden),
            Self::Remote(remote_id) => room.messages.iter().position(|m| {
                !remote_id.is_empty() && m.remote_id == *remote_id && !m.system && !m.hidden
            }),
        }
    }
}

pub fn start(chat: &mut Chat, index: usize, target: Target) {
    if let Some(room) = chat.rooms.get_mut(index) {
        if let Some(pos) = {
            let mut t = target.clone();
            t.position(room)
        } {
            let id = room.messages[pos].id;
            chat.history.jump_to_message(room.id, id);
            room.lookup.seek = None;
        } else {
            room.lookup.seek = Some(Seek::new(target));
        }
    }
}

#[derive(PartialEq, Eq)]
enum Mode {
    Batch,
    Paused,
    Continuous,
}

pub struct Seek {
    target: Target,
    before: Option<u64>,
    pages: usize,
    mode: Mode,
}

impl Seek {
    pub fn new(target: Target) -> Self {
        Self {
            target,
            before: None,
            pages: 0,
            mode: Mode::Batch,
        }
    }
}

pub fn advance(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let room = &mut chat.rooms[index];
    let Some(mut seek) = room.lookup.seek.take() else {
        return;
    };
    if !room.loading && seek.mode != Mode::Paused {
        if let Some(pos) = seek.target.position(room) {
            let m = &room.messages[pos];
            chat.history.jump_to_message(room.id, m.id);
            ui.request_repaint();
            return;
        }
        if !room.has_older {
            ui.toast("已到最早记录，未找到目标").warning();
            return;
        }
        let first = room.messages.first().map(|m| m.id);
        if seek.pages > 0 && first == seek.before {
            ui.toast("未能加载更早的记录，请重新定位").warning();
            return;
        }
        if seek.mode == Mode::Batch && seek.pages > 0 && seek.pages.is_multiple_of(5) {
            seek.mode = Mode::Paused;
        }
    }
    let mut cancel = false;
    ui.row()
        .w_fill()
        .px(10)
        .gap(6)
        .items_center()
        .h(38)
        .children(|ui| {
            let label = if seek.mode == Mode::Paused {
                format!("已加载 {} 页", seek.pages)
            } else if seek.mode == Mode::Continuous {
                format!("持续定位中 · 第 {} 页", seek.pages.max(1))
            } else {
                "正在定位…".to_owned()
            };
            ui.text(label).text_sm().muted().truncate();
            if seek.mode == Mode::Paused
                && ui
                    .button("继续定位")
                    .small()
                    .tooltip("再加载 5 页")
                    .clicked()
            {
                seek.mode = Mode::Batch;
            }
            if seek.mode != Mode::Continuous
                && ui
                    .button("一直定位")
                    .small()
                    .primary()
                    .tooltip("逐页查找到目标或最早记录，可随时取消")
                    .clicked()
            {
                seek.mode = Mode::Continuous;
            }
            ui.spacer();
            cancel = ui.button("取消定位").ghost().small().clicked();
        });
    if cancel {
        ui.request_repaint();
        return;
    }
    let load = !room.loading && seek.mode != Mode::Paused;
    if load {
        seek.before = room.messages.first().map(|m| m.id);
        seek.pages += 1;
    }
    room.lookup.seek = Some(seek);
    if load {
        chat.load_older_at(index);
        ui.request_repaint();
    }
}
