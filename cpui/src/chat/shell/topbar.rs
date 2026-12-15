//! 主窗顶栏：品牌、当前账号与会话上下文、通知/选项入口，以及应用内的窗口拖动与按钮。
//!
//! 非 macOS 主窗使用无系统边框窗口，由本栏承担标题栏职责：空白处可拖动、双击最大化、
//! 右键弹出窗口菜单，最小化/最大化/关闭按钮优先接收点击；Windows 11 的贴靠布局依赖
//! 最大化按钮上的 `maximize_button` 标记。macOS 保留系统集成标题栏，只按原生按钮安全区留白。

use cpui::{IconName, Response, Theme, Ui};

use crate::chat::groups;
use crate::chat::shell::actions::{self, Action};
use crate::chat::shell::{Host, manage, rail};
use crate::model::Chat;
use crate::preferences::{Alerts, Settings, SettingsExt as _};

pub const HEIGHT: f32 = 44.;
pub const CHROME_HEIGHT: f32 = HEIGHT + 1.;
const SHOW_BRAND_WIDTH: f32 = 620.;
const FULL_MENUS_WIDTH: f32 = 760.;

/// 启动、锁定与空会话等没有聊天顶栏内容的阶段：只保留可拖动区域与窗口按钮。
pub fn chrome(ui: &mut Ui<'_>) {
    let tr = crate::app::i18n::text(ui);
    bar(ui, |ui| {
        ui.spacer();
        if !cfg!(target_os = "macos") {
            window_controls(ui, tr);
        }
    });
}

/// 主窗正常聊天顶栏；返回账号是否已切换，供会话列表回到顶部。
pub fn show(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    socket: &mut crate::app::socket::SocketUi,
    host: &mut Host<'_>,
) -> bool {
    let tr = crate::app::i18n::text(ui);
    let width = ui.window_size().0;
    let show_brand = width >= SHOW_BRAND_WIDTH;
    let full_menus = width >= FULL_MENUS_WIDTH;
    let alerts = Settings::current(chat).alerts;
    let mut switched = false;
    bar(ui, |ui| {
        if show_brand {
            brand(ui);
            divider(ui);
        }
        if !chat.rooms.is_empty() {
            switched = rail::account_button(ui, chat, 26., host);
            context(ui, chat, tr);
        } else {
            ui.spacer();
        }
        menus(ui, chat, socket, tr, alerts, full_menus);
        if !cfg!(target_os = "macos") {
            divider(ui);
            window_controls(ui, tr);
        }
    });
    switched
}

fn bar<R>(ui: &mut Ui<'_>, f: impl FnOnce(&mut Ui<'_>) -> R) -> R {
    let t = ui.theme();
    let insets = ui.title_bar_insets();
    let height = HEIGHT.max(insets.height);
    let left = if cfg!(target_os = "macos") {
        insets.left.max(12.)
    } else {
        12.
    };
    let right = if cfg!(target_os = "macos") {
        insets.right
    } else {
        0.
    };
    ui.column().w_fill().children(|ui| {
        let result = ui
            .row()
            .w_fill()
            .h(height)
            .pl(left)
            .pr(right)
            .gap(8)
            .items_center()
            .bg(t.surface)
            .drag_window()
            .children(f);
        ui.row().w_fill().h(1).bg(t.border);
        result
    })
}

fn brand(ui: &mut Ui<'_>) {
    let t = ui.theme();
    ui.row().gap(7).items_center().children(|ui| {
        ui.row()
            .size(22., 22.)
            .center()
            .rounded(6.)
            .bg(t.accent)
            .children(|ui| {
                ui.icon(IconName::MessageCircle)
                    .size(13)
                    .text_color(t.accent_foreground);
            });
        ui.text("Icalingua").text_size(14).font_semibold();
        ui.row()
            .px(5)
            .h(16)
            .center()
            .rounded(4.)
            .bg(t.muted)
            .children(|ui| {
                ui.text("CPUI")
                    .text_size(10)
                    .font_semibold()
                    .text_color(t.muted_foreground);
            });
    });
}

fn divider(ui: &mut Ui<'_>) {
    let t = ui.theme();
    ui.row().w(1).h(16).bg(t.border);
}

fn account_identity(chat: &Chat, account: usize, tr: &crate::app::i18n::Text) -> String {
    if let Some(bridge) = &chat.bridge {
        let label = bridge.account_label(account);
        if !label.is_empty() {
            return label;
        }
        return format!("{} {account}", tr.account);
    }
    if chat.is_read_only()
        && let Some(uid) = chat.account_uid(account)
    {
        return format!("QQ {uid}");
    }
    if account == 0 {
        tr.shell_offline_demo.to_owned()
    } else {
        format!("{} {account}", tr.account)
    }
}

fn context(ui: &mut Ui<'_>, chat: &Chat, tr: &crate::app::i18n::Text) {
    let Some(room) = chat.rooms.get(chat.selected) else {
        ui.text(tr.topbar_no_room).text_sm().muted().w_fill();
        return;
    };
    let account = account_identity(chat, room.account, tr);
    let name = groups::room_name(room, chat.preferences.reading().clean_group_names);
    let room_name = if room.group && room.remote_id != 0 {
        format!("{} ({})", name, room.remote_id.unsigned_abs())
    } else {
        name.into_owned()
    };
    let label = format!("{account} · {room_name}");
    ui.text(&label)
        .text_size(13)
        .font_medium()
        .truncate()
        .tooltip(&label)
        .w_fill();
}

fn menus(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    socket: &mut crate::app::socket::SocketUi,
    tr: &crate::app::i18n::Text,
    alerts: Alerts,
    full: bool,
) {
    ui.row().gap(2).items_center().children(|ui| {
        let trigger = notification_button(ui, tr, alerts, full);
        notifications_menu(ui, &trigger, chat);
        let trigger = options_button(ui, tr, full);
        manage::dropdown(ui, &trigger, chat, socket, true);
    });
}

fn alert_label(tr: &crate::app::i18n::Text, alerts: Alerts) -> &'static str {
    match alerts {
        Alerts::All => tr.preferences_alerts_all,
        Alerts::Direct => tr.preferences_alerts_direct,
        Alerts::Off => tr.preferences_alerts_off,
    }
}

fn notification_button(
    ui: &mut Ui<'_>,
    tr: &crate::app::i18n::Text,
    alerts: Alerts,
    full: bool,
) -> Response {
    let icon = if alerts == Alerts::Off {
        IconName::BellOff
    } else {
        IconName::Bell
    };
    let tip = format!(
        "{} · {}",
        tr.topbar_notifications_tooltip,
        alert_label(tr, alerts)
    );
    let button = ui.button(tr.topbar_notifications).ghost().icon(icon);
    let button = if full {
        button.icon_end(IconName::ChevronDown)
    } else {
        button.icon_only()
    };
    button
        .tooltip(tip)
        .aria_label(tr.topbar_notifications)
        .response()
}

fn options_button(ui: &mut Ui<'_>, tr: &crate::app::i18n::Text, full: bool) -> Response {
    let button = ui.button(tr.topbar_options).ghost().icon(IconName::Menu);
    let button = if full {
        button.icon_end(IconName::ChevronDown)
    } else {
        button.icon_only()
    };
    button
        .tooltip(tr.topbar_options_tooltip)
        .aria_label(tr.topbar_options)
        .response()
}

fn notifications_menu(ui: &mut Ui<'_>, trigger: &Response, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    let account = chat.rooms.get(chat.selected).map_or(0, |room| room.account);
    let selected = chat.selected;
    let mut alert_change = None;
    let mut level_change = None;
    let mut quiet_change = None;
    let mut mute_all_change = None;
    let mut room_mute = false;
    let mut sync = false;
    ui.dropdown_menu(trigger).children(|ui| {
        let current = Settings::current(chat);
        ui.menu_label(tr.topbar_notifications);
        ui.submenu(tr.preferences_alerts)
            .icon(IconName::Bell)
            .children(|ui| {
                for (value, label) in [
                    (Alerts::All, tr.preferences_alerts_all),
                    (Alerts::Direct, tr.preferences_alerts_direct),
                    (Alerts::Off, tr.preferences_alerts_off),
                ] {
                    if ui
                        .menu_item(label)
                        .when(current.alerts == value, |item| item.icon(IconName::Check))
                        .clicked()
                    {
                        alert_change = Some(value);
                    }
                }
            });
        ui.submenu(tr.preferences_notify_level)
            .icon(IconName::BellOff)
            .children(|ui| {
                ui.menu_label("1–5 级，数字越大越优先");
                for level in 1..=5u8 {
                    if ui
                        .menu_item(format!("{level} 级"))
                        .when(current.reading.notify_level == level, |item| {
                            item.icon(IconName::Check)
                        })
                        .clicked()
                    {
                        level_change = Some(level);
                    }
                }
            });
        ui.menu_separator();
        if ui
            .menu_item(tr.preferences_quiet_nights)
            .checked(current.quiet_nights)
            .clicked()
        {
            quiet_change = Some(!current.quiet_nights);
        }
        if ui
            .menu_item(tr.preferences_mute_all)
            .checked(!current.reading.mute_all)
            .clicked()
        {
            mute_all_change = Some(!current.reading.mute_all);
        }
        if let Some(room) = chat.rooms.get(selected) {
            ui.menu_separator();
            ui.menu_label("当前会话");
            if ui.menu_item("消息免打扰").checked(room.muted).clicked() {
                room_mute = true;
            }
        }
        ui.menu_separator();
        let busy = chat.shell.navigation.is_syncing(account);
        let offline = chat.bridge.is_none();
        if ui
            .menu_item(if busy {
                "正在同步 QQ 通知设置…"
            } else {
                "同步 QQ 通知设置"
            })
            .icon(IconName::Sync)
            .disabled(offline || busy)
            .clicked()
        {
            sync = true;
        }
    });
    if let Some(value) = alert_change {
        crate::preferences::update(ui, chat, |settings| settings.alerts = value);
    }
    if let Some(level) = level_change {
        crate::preferences::update(ui, chat, |settings| {
            settings.reading.notify_level = level;
        });
    }
    if let Some(value) = quiet_change {
        crate::preferences::update(ui, chat, |settings| settings.quiet_nights = value);
    }
    if let Some(value) = mute_all_change {
        crate::preferences::update(ui, chat, |settings| settings.reading.mute_all = value);
    }
    if room_mute && chat.rooms.get(selected).is_some() {
        actions::apply(ui, chat, selected, Action::Mute);
    }
    if sync && let Err(error) = actions::sync_notifications(ui, chat, account) {
        ui.toast(error).warning();
    }
}

fn window_controls(ui: &mut Ui<'_>, tr: &crate::app::i18n::Text) {
    let t = ui.theme();
    let maximized = ui.window_maximized();
    ui.row().gap(0).h_fill().items_center().children(|ui| {
        let minimize = ui.with_theme(
            Theme {
                control_height: HEIGHT,
                ..t
            },
            |ui| {
                ui.button(tr.topbar_minimize)
                    .ghost()
                    .icon(IconName::Minus)
                    .icon_only()
                    .tooltip(tr.topbar_minimize)
                    .aria_label(tr.topbar_minimize)
                    .clicked()
            },
        );
        if minimize {
            ui.minimize_window();
        }
        let max_label = if maximized {
            tr.topbar_restore
        } else {
            tr.topbar_maximize
        };
        let max_icon = if maximized {
            IconName::WindowRestore
        } else {
            IconName::WindowMaximize
        };
        let maximize = ui.with_theme(
            Theme {
                control_height: HEIGHT,
                ..t
            },
            |ui| {
                ui.button(max_label)
                    .ghost()
                    .icon(max_icon)
                    .icon_only()
                    .maximize_button()
                    .tooltip(max_label)
                    .aria_label(max_label)
                    .clicked()
            },
        );
        if maximize {
            ui.set_window_maximized(!maximized);
        }
        let close = ui.with_theme(
            Theme {
                control_height: HEIGHT,
                ..t
            },
            |ui| {
                ui.button(tr.topbar_close)
                    .ghost()
                    .icon(IconName::Close)
                    .icon_only()
                    .tooltip(tr.topbar_close)
                    .aria_label(tr.topbar_close)
                    .clicked()
            },
        );
        if close {
            ui.request_close();
        }
    });
}
