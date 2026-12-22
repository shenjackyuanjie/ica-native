//! ICA 分组导航。顶部账号和底部编辑入口不参与分组滚动。

use std::collections::BTreeMap;

use cpui::{Align, Color, IconName, Key, Response, Shortcut, Theme, Ui};

use super::contact_avatar;
use crate::{app::windows, chat::group_editor, chat::groups::Filter, ica::IcaCommand, model::Chat};

pub const WIDTH: f32 = 68.;
const ROW: f32 = 62.;

const ONLINE_STATUSES: [(u8, &str); 6] = [
    (11, "在线"),
    (31, "离开"),
    (41, "隐身"),
    (50, "忙碌"),
    (60, "Q我吧"),
    (70, "请勿打扰"),
];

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

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, shortcut: Option<usize>, reset: bool) -> bool {
    let tr = crate::app::i18n::text(ui);
    let t = ui.theme();
    let base = chat.preferences.colors(t).rail;
    ui.column().w(WIDTH).h_fill().bg(base).children(|ui| {
        let account = chat.room().account;
        own_avatar(ui, chat, account);
        let selected = chat.groups.selected(account);
        let mut choice = shortcut;
        let mut edit = None;
        let mut toggle = None;
        let groups = chat.groups.custom(account);
        // 徽标是计数行为：跟随已保存的提醒门槛，不随未保存的草稿跳动。
        let reading = chat.preferences.committed_reading();
        let unit = if chat.groups.count_messages {
            tr.unread_suffix
        } else {
            tr.unread_chats_suffix
        };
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
                let unread = super::assistant::unread(chat, account, filter, reading);
                let button = ui.key((account, index, label, chat.room().id), |ui| {
                    item(ui, label, icon, selected == filter, unread, unit)
                });
                if button.clicked() {
                    choice = Some(index);
                }
                if let Filter::Custom(i) = filter {
                    ui.context_menu(&button).children(|ui| {
                        let room = chat.room();
                        if chat.main_room_index().is_some()
                            && (!groups[i].include_all_personal || room.group)
                        {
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
        if reset {
            ui.set_top_row(&list, 0, 0);
        }
        ui.row().w_fill().mx(12).h(1).bg(t.border);
        if item(ui, tr.rail_edit, IconName::Edit, false, 0, unit).clicked() {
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
        reset || choice.is_some()
    })
}

/// 头像固定在分组滚动区上方；只使用当前 Bridge 已确认的本人身份。
fn own_avatar(ui: &mut Ui<'_>, chat: &mut Chat, account: usize) {
    let tr = crate::app::i18n::text(ui);
    let theme = ui.theme();
    let identity = chat.account_uid(account).filter(|&uid| uid > 0);
    let name = chat
        .bridge
        .as_ref()
        .and_then(|bridge| bridge.account_display_name(account))
        .unwrap_or(tr.rail_me);
    let tip = identity.map_or_else(
        || tr.rail_self_unavailable.to_owned(),
        |_| format!("{name} · {}", tr.rail_open_self),
    );
    let clicked = ui.key(("rail-own-avatar", account, identity), |ui| {
        ui.row().w_fill().h(58).center().children(|ui| {
            ui.stack()
                .size(48, 48)
                .center()
                .rounded_full()
                .hover(|style| style.bg(theme.accent.alpha(0.14)))
                .children(|ui| {
                    contact_avatar(
                        ui,
                        chat,
                        account,
                        identity.unwrap_or_default(),
                        false,
                        name,
                        40.0,
                    );
                    ui.button("")
                        .link()
                        .absolute()
                        .inset(0)
                        .aria_label(tr.rail_open_self)
                        .tooltip(&tip)
                        .disabled(identity.is_none())
                        .clicked()
                })
        })
    });
    if let Some(uid) = identity.filter(|_| clicked) {
        // 与通讯录共用打开方式，已有会话和草稿不会被重建，首次打开可直接拉取历史。
        let previous = chat.selected;
        match chat.open_room(account, uid, name.to_owned()) {
            Ok(index) => {
                chat.shell
                    .navigation
                    .visit(&chat.rooms[previous], &chat.rooms[index]);
                chat.shell.list_open = false;
                chat.shell.reveal = true;
                if !chat.preferences.keep_chat_list_search_on_open {
                    chat.shell.query.clear();
                }
                if windows::detached(ui, chat) {
                    windows::open(ui, chat);
                }
            }
            Err(error) => {
                ui.toast(error).warning();
            }
        }
        // 头像也可以用回车激活，不能把本次按键交给切换后的输入区。
        ui.take_key(Key::Enter);
        ui.request_repaint();
    }
}

fn item(
    ui: &mut Ui<'_>,
    label: &str,
    icon: IconName,
    selected: bool,
    count: usize,
    unit: &str,
) -> Response {
    let tr = crate::app::i18n::text(ui);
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
                        ui.text(super::sidebar::badge_label(count))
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
                        hit.aria_description(format_args!("{count} {unit}"))
                            .tooltip(label)
                            .response()
                    }
                },
            )
        })
}

pub fn account_button(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    size: f32,
    host: &mut crate::chat::shell::Host<'_>,
) -> bool {
    let tr = crate::app::i18n::text(ui);
    let account = chat.room().account;
    let mut accounts = BTreeMap::new();
    for (i, room) in chat.rooms.iter().enumerate() {
        accounts.entry(room.account).or_insert(i);
    }
    let t = ui.theme();
    let label = |number| {
        let identity = chat
            .bridge
            .as_ref()
            .map_or_default(|b| b.account_label(number));
        if identity.is_empty() {
            format!("{} {number}", tr.account)
        } else {
            identity
        }
    };
    let single = accounts.len() == 1;
    let name = if account == 0 {
        tr.rail_me
    } else {
        chat.bridge
            .as_ref()
            .and_then(|bridge| bridge.account_display_name(account))
            .unwrap_or(tr.account)
    };
    let trigger = ui.row().h(size).px(4).items_center().gap(2).children(|ui| {
        ui.row().max_w(140).children(|ui| {
            ui.text(name).text_size(13).font_medium().truncate();
        });
        ui.icon(IconName::ChevronDown)
            .size(12)
            .text_color(t.muted_foreground);
        ui.with_theme(
            Theme {
                control_height: size,
                ..t
            },
            |ui| {
                ui.button("")
                    .link()
                    .absolute()
                    .inset(0)
                    .aria_label(if single {
                        "账号菜单"
                    } else {
                        tr.rail_switch_account
                    })
                    .tooltip(if single {
                        name.to_owned()
                    } else {
                        format!("{name} · {}", tr.rail_switch_account)
                    })
                    .response()
            },
        )
    });
    let mut next = None;
    let mut status = None;
    ui.dropdown_menu(&trigger).children(|ui| {
        // 账号列表放在最上面，切换账号不必先跨过在线状态选项。
        for (number, index) in accounts {
            if ui
                .menu_item(label(number))
                .when(number == account, |item| item.icon(IconName::Check))
                .clicked()
                && number != account
            {
                next = Some(index);
            }
        }
        // 离线演示没有可发送的连接，不展示在线状态入口。
        if chat.bridge.is_some() {
            let ready = chat.account_uid(account).is_some();
            ui.menu_separator();
            ui.submenu("在线状态").children(|ui| {
                ui.menu_label(format!("仅作用于 {}", label(account)));
                for (code, name) in ONLINE_STATUSES {
                    if ui.menu_item(name).disabled(!ready).clicked() {
                        status = Some((code, name));
                    }
                }
            });
        }
        // 锁定与注销只作用于本机或当前账号，均从账号菜单主动发起。
        ui.menu_separator();
        if host.lock.has_password() {
            if ui.menu_item("锁定").icon(IconName::Lock).clicked() {
                host.lock.lock_now();
                ui.request_repaint();
                ui.waker().wake();
            }
            if ui.menu_item("修改锁定口令…").clicked() {
                crate::app::lock::view::open_settings(ui, host.lock);
            }
        } else if ui.menu_item("设置锁定口令…").icon(IconName::Lock).clicked() {
            crate::app::lock::view::open_settings(ui, host.lock);
        }
        if chat.bridge.is_some()
            && account != 0
            && ui
                .menu_item("注销当前账号…")
                .icon(IconName::LogOut)
                .clicked()
        {
            host.account.request_logout(account);
        }
    });
    // 只在用户点选状态项时提交；打开菜单或绘制账号列表都不发送。
    if let Some((code, name)) = status {
        match chat.dispatch_account(account, IcaCommand::SetOnlineStatus(code)) {
            Ok(()) => {
                ui.toast(format!("已请求切换在线状态为 {name}"));
            }
            Err(error) => {
                ui.toast(error).warning();
            }
        }
    }
    if let Some(index) = next {
        chat.shell.query.clear();
        chat.shell.unread_only = false;
        if chat.main_room_index().is_some() {
            chat.select(index);
            chat.focus_composer = !chat.shell.list_open;
        } else {
            // 空态切换列表作用域，不自动进入或标读第一条会话。
            chat.end_startup_selection();
            chat.selected = index;
        }
        // 菜单回车不可触发发送。
        ui.take_key(cpui::Key::Enter);
    }
    next.is_some()
}
