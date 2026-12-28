//! 主窗系统标题栏下方的应用工具栏：品牌、当前账号与会话上下文、通知/选项入口。
//! 窗口管理与原生标题栏完全交由操作系统，这里不承担拖动、贴靠或窗口按钮职责。

use cpui::{IconName, Response, Theme, Ui};

use crate::chat::groups;
use crate::chat::shell::actions::{self, Action};
use crate::chat::shell::{Host, manage, rail};
use crate::model::Chat;
use crate::preferences::{Alerts, Settings, SettingsExt as _};

pub const HEIGHT: f32 = 44.;
const SHOW_BRAND_WIDTH: f32 = 620.;
const FULL_MENUS_WIDTH: f32 = 760.;
/// 有效逻辑宽度低于此值时，把当前会话、通知与选项收进同一个紧凑菜单。
const COMPACT_MENUS_WIDTH: f32 = 300.;

/// 应用顶栏实际占用的高度（含底部分隔线）。
pub fn height() -> f32 {
    HEIGHT + 1.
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
    let compact = width < COMPACT_MENUS_WIDTH;
    let show_brand = !compact && width >= SHOW_BRAND_WIDTH;
    let full_menus = !compact && width >= FULL_MENUS_WIDTH;
    let alerts = Settings::current(chat).alerts;
    let mut switched = false;
    bar(ui, compact, |ui| {
        if show_brand {
            brand(ui);
            divider(ui);
        }
        if !chat.rooms.is_empty() {
            switched = rail::account_button(ui, chat, if compact { 24. } else { 26. }, host);
            if compact {
                ui.spacer();
            } else {
                context(ui, chat, tr);
            }
        } else {
            ui.spacer();
        }
        #[cfg(target_env = "ohos")]
        if reconnect_button(ui, chat, compact) {
            ui.request_repaint();
        }
        if compact {
            overflow_menu(ui, chat, socket, tr);
        } else {
            menus(ui, chat, socket, tr, alerts, full_menus);
        }
    });
    switched
}

/// Bridge 监督任务耗尽自动重试后，允许用户在不重启应用的情况下重建连接。
///
/// 只在 OpenHarmony 壳显示：桌面端仍由完整配置启动流程管理连接，避免在没有可复用
/// 配置的情况下显示一个无法执行的按钮。
#[cfg(target_env = "ohos")]
pub(super) fn reconnect_button(ui: &mut Ui<'_>, chat: &mut Chat, compact: bool) -> bool {
    let account = chat
        .main_room_index()
        .map(|index| chat.rooms[index].account)
        .filter(|&account| account != 0)
        .or_else(|| {
            chat.bridge
                .as_ref()
                .and_then(|bridge| bridge.first_session_account())
        })
        .unwrap_or(1);
    let Some(bridge) = &chat.bridge else {
        return false;
    };
    if !bridge.needs_reconnect(account) {
        return false;
    }
    let button = ui
        .button("重试连接")
        .icon(IconName::Refresh)
        .small()
        .tooltip("重新创建 Bridge 连接")
        .aria_label("重试连接");
    let button = if compact { button.icon_only() } else { button };
    if button.clicked() {
        chat.shell.request_reconnect();
        true
    } else {
        false
    }
}

fn bar<R>(ui: &mut Ui<'_>, compact: bool, f: impl FnOnce(&mut Ui<'_>) -> R) -> R {
    let t = ui.theme();
    let padding = if compact { 4. } else { 12. };
    ui.column().w_fill().children(|ui| {
        let result = ui
            .row()
            .w_fill()
            .h(HEIGHT)
            .pl(padding)
            .pr(padding)
            .gap(if compact { 4. } else { 8. })
            .items_center()
            .bg(t.surface)
            .children(f);
        ui.row().w_fill().h(1).bg(t.border);
        result
    })
}

fn brand(ui: &mut Ui<'_>) {
    let t = ui.theme();
    ui.row().gap(7).items_center().children(|ui| {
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

fn context(ui: &mut Ui<'_>, chat: &mut Chat, tr: &crate::app::i18n::Text) {
    let Some(selected) = chat.main_room_index() else {
        ui.text(tr.topbar_no_room).text_sm().muted().w_fill();
        return;
    };
    let room = &chat.rooms[selected];
    let name = groups::room_name(room, chat.preferences.reading().clean_group_names);
    let room_name = if room.group && room.remote_id != 0 {
        format!("{} ({})", name, room.remote_id.unsigned_abs())
    } else {
        name.into_owned()
    };
    let label = room_name;
    let quick = actions::is_quick(chat, room);
    let identity = (room.account, room.id, room.remote_id);
    let chevron = ui.theme().muted_foreground;
    let picked = ui.key(("topbar-room", identity.0, identity.1, identity.2), |ui| {
        let trigger = ui
            .row()
            .w_fill()
            .h_fill()
            .items_center()
            .gap(4)
            .children(|ui| {
                ui.text(&label)
                    .text_size(13)
                    .font_medium()
                    .truncate()
                    .w_fill();
                ui.icon(IconName::ChevronDown).size(14).text_color(chevron);
                ui.with_theme(
                    Theme {
                        control_height: HEIGHT,
                        ..ui.theme()
                    },
                    |ui| {
                        ui.button("")
                            .link()
                            .absolute()
                            .inset(0)
                            .aria_label(tr.topbar_room_actions)
                            .response()
                    },
                )
            });
        let mut picked = None;
        ui.dropdown_menu(&trigger).children(|ui| {
            if let Some(room) = chat.rooms.get(selected)
                && (room.account, room.id, room.remote_id) == identity
            {
                picked = actions::topbar_menu(ui, room, quick);
            }
        });
        picked
    });
    if let Some(action) = picked
        && let Some(index) = chat
            .rooms
            .iter()
            .position(|room| (room.account, room.id, room.remote_id) == identity)
    {
        actions::apply(ui, chat, index, action);
    }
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

#[derive(Default)]
struct NoticeOutcome {
    alert: Option<Alerts>,
    level: Option<u8>,
    quiet_nights: Option<bool>,
    mute_all: Option<bool>,
    room_mute: bool,
    sync: bool,
}

fn notifications_menu(ui: &mut Ui<'_>, trigger: &Response, chat: &mut Chat) {
    let selected = chat.selected;
    let outcome = ui
        .dropdown_menu(trigger)
        .children(|ui| notification_items(ui, chat, selected))
        .unwrap_or_default();
    apply_notifications(ui, chat, selected, outcome);
}

/// 极窄视口把通知与选项收进同一个菜单：窗口控制区优先保留，两个入口仍可达。
fn overflow_menu(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    socket: &mut crate::app::socket::SocketUi,
    tr: &crate::app::i18n::Text,
) {
    let t = ui.theme();
    let selected = chat.selected;
    let room = chat.main_room_index().map(|index| &chat.rooms[index]);
    let identity = room.map(|room| (room.account, room.id, room.remote_id));
    let quick = room.map(|room| actions::is_quick(chat, room));
    let key = (
        "topbar-more",
        identity.map_or(0, |value| value.0),
        identity.map_or(0, |value| value.1),
        identity.map_or(0, |value| value.2),
        identity.is_some(),
    );
    let (notices, options, room_action) = ui.key(key, |ui| {
        let trigger = ui.with_theme(
            Theme {
                control_height: 30.,
                ..t
            },
            |ui| {
                ui.button(tr.topbar_more)
                    .icon(IconName::More)
                    .ghost()
                    .icon_only()
                    .tooltip(tr.topbar_more_tooltip)
                    .aria_label(tr.topbar_more)
                    .response()
            },
        );
        let mut notices = None;
        let mut options = None;
        let mut room_action = None;
        let _ = ui.dropdown_menu(&trigger).children(|ui| {
            let tr = crate::app::i18n::text(ui);
            if let Some(quick) = quick
                && let Some(room) = chat.rooms.get(selected)
                && identity == Some((room.account, room.id, room.remote_id))
            {
                ui.submenu(tr.topbar_room_actions)
                    .icon(IconName::MessageCircle)
                    .children(|ui| {
                        room_action = actions::topbar_menu(ui, room, quick);
                    });
            }
            ui.submenu(tr.topbar_notifications)
                .icon(IconName::Bell)
                .children(|ui| {
                    notices = Some(notification_items(ui, chat, selected));
                });
            ui.submenu(tr.topbar_options)
                .icon(IconName::Menu)
                .children(|ui| {
                    options = Some(manage::section(ui, chat, socket, true));
                });
        });
        (notices, options, room_action)
    });
    if let Some(outcome) = notices {
        apply_notifications(ui, chat, selected, outcome);
    }
    if let Some(outcome) = options {
        manage::apply_outcome(ui, chat, outcome);
    }
    if let Some(action) = room_action
        && let Some(identity) = identity
        && let Some(index) = chat
            .rooms
            .iter()
            .position(|room| (room.account, room.id, room.remote_id) == identity)
    {
        actions::apply(ui, chat, index, action);
    }
}
fn notification_items(ui: &mut Ui<'_>, chat: &Chat, selected: usize) -> NoticeOutcome {
    let tr = crate::app::i18n::text(ui);
    let account = chat.rooms.get(selected).map_or(0, |room| room.account);
    let current = Settings::current(chat);
    let mut outcome = NoticeOutcome::default();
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
                    outcome.alert = Some(value);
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
                    outcome.level = Some(level);
                }
            }
        });
    ui.menu_separator();
    if ui
        .menu_item(tr.preferences_quiet_nights)
        .checked(current.quiet_nights)
        .clicked()
    {
        outcome.quiet_nights = Some(!current.quiet_nights);
    }
    if ui
        .menu_item(tr.preferences_mute_all)
        .checked(!current.reading.mute_all)
        .clicked()
    {
        outcome.mute_all = Some(!current.reading.mute_all);
    }
    if let Some(room) = chat.rooms.get(selected) {
        ui.menu_separator();
        ui.menu_label("当前会话");
        if ui.menu_item("消息免打扰").checked(room.muted).clicked() {
            outcome.room_mute = true;
        }
    }
    ui.menu_separator();
    let busy = chat.shell.navigation.is_syncing(account);
    // Bridge 存在不代表当前账号在线：断线会清掉就绪与身份确认，必须按当前账号判定。
    let connected = chat.bridge.is_some() && chat.account_uid(account).is_some();
    if ui
        .menu_item(if busy {
            "正在同步 QQ 通知设置…"
        } else {
            "同步 QQ 通知设置"
        })
        .icon(IconName::Sync)
        .disabled(!connected || busy || !actions::can_sync(chat, account))
        .clicked()
    {
        outcome.sync = true;
    }
    outcome
}

fn apply_notifications(ui: &mut Ui<'_>, chat: &mut Chat, selected: usize, outcome: NoticeOutcome) {
    if let Some(value) = outcome.alert {
        crate::preferences::update(ui, chat, |settings| settings.alerts = value);
    }
    if let Some(level) = outcome.level {
        crate::preferences::update(ui, chat, |settings| {
            settings.reading.notify_level = level;
        });
    }
    if let Some(value) = outcome.quiet_nights {
        crate::preferences::update(ui, chat, |settings| settings.quiet_nights = value);
    }
    if let Some(value) = outcome.mute_all {
        crate::preferences::update(ui, chat, |settings| settings.reading.mute_all = value);
    }
    if outcome.room_mute && chat.rooms.get(selected).is_some() {
        actions::apply(ui, chat, selected, Action::Mute);
    }
    if outcome.sync {
        let account = chat.rooms.get(selected).map_or(0, |room| room.account);
        if let Err(error) = actions::sync_notifications(ui, chat, account) {
            ui.toast(error).warning();
        }
    }
}
