//! ICA 分组导航。顶部账号和底部编辑入口不参与分组滚动。

use std::collections::BTreeMap;

use cpui::{Align, Color, Gradient, IconName, Response, Shortcut, Theme, Ui};

use crate::{group_editor, groups::Filter, model::Chat};

pub const WIDTH: f32 = 68.;
const ROW: f32 = 62.;

fn category(index: usize) -> Filter {
    match index {
        0 => Filter::All,
        1 => Filter::Group,
        2 => Filter::Private,
        n => Filter::Custom(n - 3),
    }
}

pub fn shortcut(ui: &Ui<'_>, chat: &Chat) -> Option<usize> {
    if !ui.input().preedit.is_empty() {
        return None;
    }
    let count = chat.groups.custom(chat.room().account).len() + 3;
    ('1'..='9')
        .take(count)
        .position(|k| ui.shortcut_pressed(Shortcut::new(k).ctrl()))
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, shortcut: Option<usize>) -> bool {
    let tr = crate::i18n::text(ui);
    let t = ui.theme();
    let base = chat.preferences.colors(t).rail;
    ui.column().w(WIDTH).h_fill().bg(base).children(|ui| {
        let switched = ui
            .row()
            .w_fill()
            .h(68)
            .center()
            .children(|ui| account_button(ui, chat, 38.));
        let account = chat.room().account;
        let selected = chat.groups.selected(account);
        let mut choice = shortcut;
        let mut edit = None;
        let mut toggle = None;
        let groups = chat.groups.custom(account);
        let list = ui
            .list(3 + groups.len())
            .fill()
            .row_height(ROW)
            .show(|ui, index| {
                let filter = category(index);
                let (label, icon) = match filter {
                    Filter::All => (tr.rail_all_chats, IconName::MessageCircle),
                    Filter::Group => (tr.rail_group, IconName::Users),
                    Filter::Private => (tr.rail_private, IconName::User),
                    Filter::Custom(i) => (groups[i].name.as_str(), IconName::Folder),
                };
                let unread = chat.groups.unread(account, &chat.rooms, filter);
                let button = ui.key((account, index, label, chat.room().id), |ui| {
                    item(ui, label, icon, selected == filter, unread)
                });
                if button.clicked() {
                    choice = Some(index);
                }
                if let Filter::Custom(i) = filter {
                    ui.context_menu(&button).children(|ui| {
                        let room = chat.room();
                        if !groups[i].include_all_personal || room.group {
                            let member = groups[i].rooms.contains(&room.remote_id);
                            let action = if member {
                                tr.rail_remove_room
                            } else {
                                tr.rail_add_room
                            };
                            if ui.menu_item(action).clicked() {
                                toggle = Some(i);
                            }
                        }
                        if ui
                            .menu_item(tr.rail_edit_group)
                            .icon(IconName::Edit)
                            .clicked()
                        {
                            edit = Some(i);
                        }
                    });
                }
            });
        if let Some(index) = shortcut {
            ui.scroll_to_row(&list, index);
        }
        if switched {
            ui.set_top_row(&list, 0, 0);
        }
        ui.row().w_fill().mx(12).h(1).bg(t.border);
        if item(ui, tr.rail_edit, IconName::Edit, false, 0).clicked() {
            group_editor::open(chat);
        } else if let Some(i) = edit {
            group_editor::open_at(chat, account, i);
        }
        if let Some(index) = toggle {
            match chat.groups.toggle(account, index, chat.room().remote_id) {
                Ok(()) => {
                    ui.toast(tr.shell_group_updated).success();
                }
                Err(message) => {
                    ui.toast(message).warning();
                }
            }
        }
        if let Some(index) = choice {
            chat.groups.select(account, category(index));
        }
        switched || choice.is_some()
    })
}

fn item(ui: &mut Ui<'_>, label: &str, icon: IconName, selected: bool, count: usize) -> Response {
    let tr = crate::i18n::text(ui);
    let t = ui.theme();
    let active = if t.is_dark() {
        Color::hex(0x4fd5e6)
    } else {
        Color::hex(0x00768a)
    };
    let normal = if t.is_dark() {
        Color::hex(0xc2cad6)
    } else {
        Color::hex(0x49576b)
    };
    let color = if selected { active } else { normal };
    ui.column()
        .w_fill()
        .h(ROW)
        .mx(3)
        .center()
        .gap(4)
        .rounded_md()
        .when(selected, |c| c.bg(active.alpha(0.10)))
        .hover(|s| s.bg(color.alpha(0.09)))
        .active(|s| s.bg(color.alpha(0.16)))
        .children(|ui| {
            ui.icon(icon).size(25).text_color(color);
            ui.text(label)
                .text_color(color)
                .text_size(12)
                .font_medium()
                .truncate()
                .w(62)
                .text_align(Align::Center);
            if count > 0 {
                ui.row()
                    .absolute()
                    .top(3)
                    .right(6)
                    .center()
                    .h(17)
                    .min_w(17)
                    .px(4)
                    .rounded_full()
                    .bg(Color::hex(0xe7374d))
                    .children(|ui| {
                        let n = if count > 99 {
                            "99+".to_owned()
                        } else {
                            count.to_string()
                        };
                        ui.text(n)
                            .text_color(Color::hex(0xffffff))
                            .text_size(11)
                            .tabular_nums(true)
                            .font_semibold();
                    });
            }
            ui.with_theme(
                Theme {
                    control_height: ROW,
                    ..t
                },
                |ui| {
                    let hit = ui.button("").link().absolute().inset(0).aria_label(label);
                    if icon == IconName::Edit {
                        hit.tooltip(tr.rail_edit_group).response()
                    } else {
                        hit.aria_description(format_args!("{count} {}", tr.unread_suffix))
                            .tooltip(label)
                            .response()
                    }
                },
            )
        })
}

pub fn account_button(ui: &mut Ui<'_>, chat: &mut Chat, size: f32) -> bool {
    let tr = crate::i18n::text(ui);
    let account = chat.room().account;
    let mut accounts = BTreeMap::new();
    for (i, room) in chat.rooms.iter().enumerate() {
        accounts.entry(room.account).or_insert(i);
    }
    let t = ui.theme();
    let avatar = chat
        .account_uid(account)
        .and_then(|uid| chat.avatar(account, uid, false));
    let gradient = Gradient::linear(145., Color::hex(0x2f9eb4), Color::hex(0x384d99));
    let trigger = ui
        .row()
        .size(size, size)
        .center()
        .bg_gradient(gradient)
        .rounded_full()
        .children(|ui| {
            if let Some(photo) = &avatar {
                ui.avatar(tr.rail_me).image(photo).size(size);
            } else {
                let name = if account == 0 {
                    tr.rail_me.to_owned()
                } else {
                    account.to_string()
                };
                ui.text(name)
                    .text_color(Color::hex(0xffffff))
                    .text_size(16)
                    .font_semibold();
            }
            if accounts.len() == 1 {
                return None;
            }
            ui.row()
                .absolute()
                .bottom(-2)
                .right(-2)
                .size(14, 14)
                .rounded_full()
                .bg(t.surface)
                .center()
                .children(|ui| {
                    ui.icon(IconName::ChevronDown).size(12);
                });
            Some(ui.with_theme(
                Theme {
                    control_height: size,
                    ..t
                },
                |ui| {
                    ui.button("")
                        .link()
                        .absolute()
                        .inset(0)
                        .aria_label(tr.rail_switch_account)
                        .tooltip(format_args!(
                            "{} {account} · {}",
                            tr.account, tr.rail_switch_account
                        ))
                        .response()
                },
            ))
        });
    let Some(trigger) = trigger else {
        return false;
    };
    let mut next = None;
    ui.dropdown_menu(&trigger).children(|ui| {
        for (number, index) in accounts {
            if ui
                .menu_item(format_args!("{} {number}", tr.account))
                .when(number == account, |item| item.icon(IconName::Check))
                .clicked()
                && number != account
            {
                next = Some(index);
            }
        }
    });
    if let Some(index) = next {
        chat.shell.query.clear();
        chat.shell.unread_only = false;
        chat.select(index);
        // 仅窄屏保留列表；双栏切换账号后可直接输入，菜单回车不可触发发送。
        ui.take_key(cpui::Key::Enter);
        chat.focus_composer = !chat.shell.list_open;
    }
    next.is_some()
}
