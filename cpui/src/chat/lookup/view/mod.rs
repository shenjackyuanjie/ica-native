//! 每个会话一个非模态检索窗口。没有发送入口，也不依赖主窗当前选中了哪个会话。

mod results;
mod roam;
mod senders;
mod toolbar;

use cpui::{Options, Ui, Window};

use crate::chat::lookup::Tab;
use crate::chat::lookup::archive::{self, Hit};
use crate::chat::lookup::view::roam::show_roam_tab;
use crate::chat::shell::AvatarShapeUi as _;
use crate::{app::windows, directory, model::Chat};

pub fn show_window(ui: &mut Ui<'_>, chat: &mut Chat, key: (usize, i64)) {
    let Some(index) = chat.rooms.iter().position(|r| (r.account, r.id) == key) else {
        ui.close_window();
        return;
    };
    if ui.take_key(cpui::Key::Escape) {
        ui.close_window();
        return;
    }
    ui.set_title(format!("聊天记录 · {}", chat.rooms[index].name));
    if let Some(wait) = archive::check_timeouts(chat, index) {
        ui.request_repaint_after(wait);
    }
    if let Some(wait) = crate::chat::lookup::roam::tick(chat, index) {
        ui.request_repaint_after(wait);
    }
    let t = ui.theme();
    let mut jump = None;
    ui.column().fill().bg(t.background).children(|ui| {
        let state = &mut chat.rooms[index].lookup;
        let action = toolbar::toolbar(ui, state);
        ui.row().w_fill().h(1).bg(t.border);
        if state.tab == Tab::Roam {
            ui.column()
                .fill()
                .p(12)
                .children(|ui| show_roam_tab(ui, chat, index));
            return;
        }
        let action = action.or(results::results(ui, chat, index));
        let state = &mut chat.rooms[index].lookup;
        match action {
            Some(Action::Jump(hit)) => jump = Some(hit),
            Some(Action::Members) => {
                if let Err(reason) = directory::load_members(chat, index, true) {
                    ui.toast(reason).warning();
                }
            }
            Some(Action::Stop) => match state.tab {
                Tab::Global => state.global.stop(),
                Tab::Sender => state.sender.stop(),
                _ => {}
            },
            Some(action) => {
                if let Action::Sender(id, name) = &action {
                    let form = &mut state.sender.form;
                    form.selected_id = (*id > 0).then_some(*id);
                    form.selected_name.clone_from(name);
                    form.query = if *id > 0 {
                        id.to_string()
                    } else {
                        name.clone()
                    };
                }
                let more = matches!(action, Action::More);
                if !more {
                    state.located = None;
                    state.reset_results = true;
                    state.picking_sender = false;
                }
                match state.tab {
                    Tab::Room => archive::request_room(chat, index, more),
                    Tab::Global => archive::request_global(chat, index),
                    Tab::Sender => archive::request_sender(chat, index, more),
                    Tab::Roam => unreachable!(),
                }
            }
            None => return,
        }
        ui.request_repaint();
    });
    if let Some(hit) = jump {
        let detached = windows::is_open(ui, hit.room_id);
        if let Some(target) = archive::jump_to_hit(chat, &hit, detached) {
            chat.rooms[index].lookup.located = Some((hit.room_id, hit.target));
            if detached {
                windows::open_at(ui, chat, target);
            } else {
                chat.shell.list_open = false;
                ui.open_window(Window::MAIN, Options::new("Icalingua · CPUI"));
            }
        } else {
            ui.toast("目标会话已不可用").warning();
        }
    }
}

enum Action {
    Search,
    More,
    Stop,
    Members,
    Sender(i64, String),
    Jump(Hit),
}

fn avatar(ui: &mut Ui<'_>, chat: &Chat, account: usize, id: i64, name: &str) {
    if chat.preferences.hide_avatars {
        return;
    }
    let image = (id > 0).then(|| chat.avatar(account, id, false)).flatten();
    let label = name.chars().next().unwrap_or('?').to_string();
    chat.preferences
        .reading()
        .avatar_shape
        .show(ui, &label, 0x46899D, 38., image.as_ref());
}
