//! 会话导航、窗口分栏和全局外观。

mod actions;
pub mod assistant;
mod avatar;
mod demo_guide;
mod header;
mod layout;
mod manage;
mod palette;
mod preview;
mod rail;
mod room_row;
mod sidebar;
#[cfg(test)]
#[path = "tests/shell.rs"]
mod tests;
pub mod topbar;
#[cfg(test)]
#[path = "tests/topbar.rs"]
mod topbar_tests;

use cpui::{IconName, Key, Shortcut, Ui};

use crate::chat::groups;
use crate::model::Chat;
use crate::{app::windows, directory, preferences};
use actions::Action;
use header::header;
use sidebar::sidebar;

pub use actions::{event, ignore_sender, mark_read, options_at_width};
pub use avatar::{
    AvatarShape, AvatarShapeUi, contact_avatar, room_avatar, room_avatar_with_speaker,
};
pub use palette::{
    ChatColors, high_contrast_theme, ica_theme, pitch_black_theme, theme, winc_day_theme,
    winc_night_theme, winc_paper_theme, winc_slate_theme,
};
pub use room_row::list_preview as room_list_preview;

#[derive(Default)]
pub struct Shell {
    navigation: manage::Navigation,
    query: String,
    unread_only: bool,
    show_hidden: bool,
    reveal: bool,
    pub list_open: bool,
    removing: Option<(usize, i64, i64)>,
    /// 群助手各账号的折叠状态。
    assistant: assistant::State,
    /// 用户拖动后的会话列表宽度；`None` 时按窗口宽度自适应。
    list_width: Option<f32>,
    layout_loaded: bool,
    layout_dirty: bool,
    /// 窗口在响应式断点附近调整大小时，保留当前模式，避免 719/720 像素来回切换整套布局。
    narrow_layout: Option<bool>,
    /// 请求宿主重新创建 Bridge；由界面线程设置，下一帧统一执行，避免在绘制期间替换连接。
    reconnect_requested: bool,
}

impl Shell {
    /// 标记一次手动重连请求，由宿主在下一次更新周期消费。
    pub fn request_reconnect(&mut self) {
        self.reconnect_requested = true;
    }

    /// 取出手动重连请求，确保一次点击只重建一条连接。
    pub fn take_reconnect_requested(&mut self) -> bool {
        std::mem::take(&mut self.reconnect_requested)
    }

    pub fn reset_account(&mut self, account: usize) {
        self.navigation.reset_account(account);
    }

    fn load_layout(&mut self) {
        if self.layout_loaded {
            return;
        }
        self.layout_loaded = true;
        self.list_width = layout::read_list_width(layout::state_directory().as_deref());
    }

    fn narrow_mode(&mut self, width: f32) -> bool {
        const ENTER: f32 = 720.0;
        const EXIT: f32 = 760.0;
        let narrow = match self.narrow_layout {
            Some(true) if width < EXIT => true,
            Some(false) if width >= ENTER => false,
            _ => width < ENTER,
        };
        self.narrow_layout = Some(narrow);
        narrow
    }
}

/// 账号菜单与快捷键共享的宿主状态：注销与锁定不属于聊天数据。
pub struct Host<'a> {
    pub account: &'a mut crate::app::account::Account,
    pub lock: &'a mut crate::app::lock::Lock,
}

/// 主窗标题对齐原版：当前会话名加应用名，有未读会话时前置未读数与最近未读会话。
pub fn window_title(chat: &Chat) -> String {
    let reading = chat.preferences.reading();
    let title = chat
        .main_room_index()
        .map(|index| &chat.rooms[index])
        .filter(|room| chat.bridge.is_none() || room.account != 0)
        .map(|room| groups::room_name(room, reading.clean_group_names).into_owned())
        .filter(|name| !name.is_empty())
        .map_or_else(
            || "Icalingua++".to_owned(),
            |name| format!("{name} — Icalingua++"),
        );
    let unread = chat
        .rooms
        .iter()
        .filter(|room| assistant::counts_unread(room, reading));
    let count = unread.clone().count();
    let Some(latest) = unread.max_by_key(|room| room.activity_ms) else {
        return title;
    };
    let latest = groups::room_name(latest, reading.clean_group_names);
    format!("({count} : {latest}) {title}")
}

pub fn show(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    socket: &mut crate::app::socket::SocketUi,
    host: &mut Host<'_>,
) {
    let tr = crate::app::i18n::text(ui);
    let width = ui.window_size().0;
    let narrow = chat.shell.narrow_mode(width);
    let search = ui.shortcut_pressed(Shortcut::command('k'));
    if !narrow || chat.focus_composer {
        chat.shell.list_open = false;
    } else if chat.main_room_index().is_none() || search || ui.back_pressed() {
        chat.shell.list_open = true;
    }
    let t = ui.theme();
    if chat.rooms.is_empty() || (chat.bridge.is_some() && chat.room().account == 0) {
        ui.column().fill().children(|ui| {
            empty_status(ui, chat);
            ui.column().fill().center().gap(10).muted().children(|ui| {
                ui.icon(IconName::MessageCircle).size(36);
                ui.text(&chat.status);
                if chat.bridge.is_some() && ui.button("Noticer 设置").outline().clicked() {
                    preferences::open_noticer(ui, chat, None);
                }
                if !chat.accounts().is_empty()
                    && ui.button(tr.shell_contacts).icon(IconName::Users).clicked()
                {
                    directory::open(chat);
                }
            });
        });
        if chat.bridge.is_some() {
            preferences::show(ui, chat);
        }
        return;
    }
    manage::reconcile(chat);
    // 会话列表右键与聊天头部会话选项都会读取快捷会话状态，进入界面绘制前统一加载一次，
    // 避免未展开管理菜单时把已保存的快捷会话误判成未加入。
    chat.shell.navigation.ensure_loaded(&chat.groups);
    // 清理/同步的等待有截止时间：没有新的输入时也要在超时点唤醒界面结算回滚。
    if let Some(delay) = manage::next_wake(chat) {
        ui.request_repaint_after(delay);
    }
    navigate(ui, chat);
    let colors = chat.preferences.colors(t);
    let has_rail = !chat.groups.disable_chat_group && !chat.groups.hide_chat_group_sidebar;
    let shortcut = has_rail.then(|| rail::shortcut(ui, chat)).flatten();
    if shortcut.is_some() {
        chat.shell.list_open = narrow;
    }
    let reduce_motion = ui.theme().motion == 0.0;
    let shake = chat.desktop.shake_offset(ui, reduce_motion);
    ui.column().fill().children(|ui| {
        let switched = topbar::show(ui, chat, socket, host);
        ui.row()
            .fill()
            .pl(shake.max(0.0))
            .pr((-shake).max(0.0))
            .bg(t.background)
            .children(|ui| {
                if !narrow || chat.shell.list_open {
                    let mut reset = switched;
                    let mut remaining = width - shake.abs();
                    if has_rail {
                        reset = rail::show(ui, chat, shortcut, reset);
                        remaining -= rail::WIDTH;
                    }
                    if narrow {
                        ui.column()
                            .w(remaining)
                            .h_fill()
                            .bg(colors.sidebar)
                            .children(|ui| {
                                if chat.main_room_index().is_none() {
                                    empty_status(ui, chat);
                                }
                                sidebar(ui, chat, search, reset, socket);
                            });
                        return;
                    }
                    chat.shell.load_layout();
                    let default_side = (remaining * 0.29).clamp(264.0, 332.0);
                    // 先把保存宽度收口到当前窗口可见范围，避免窄窗里只点一下分隔条就把较小的
                    // 显示宽度误当成用户的新选择写回；窗口变宽后仍恢复原保存宽度。
                    let available_max = (remaining - layout::DIVIDER - layout::CONVERSATION_MIN)
                        .clamp(layout::LIST_MIN, layout::LIST_MAX);
                    let initial = chat
                        .shell
                        .list_width
                        .unwrap_or(default_side)
                        .clamp(layout::LIST_MIN, available_max);
                    let mut side = initial;
                    // 分栏控件只把用户拖动或键盘调整写回 side；窗口收窄时的显示收口不改保存值。
                    ui.resizable(&mut side)
                        .min(layout::LIST_MIN)
                        .max(layout::LIST_MAX)
                        .min_rest(layout::CONVERSATION_MIN)
                        .first(|ui| {
                            ui.column().fill().bg(colors.sidebar).children(|ui| {
                                sidebar(ui, chat, search, reset, socket);
                            });
                        })
                        .second(|ui| conversation(ui, chat, narrow));
                    if (side - initial).abs() > f32::EPSILON {
                        chat.shell.list_width = Some(side);
                        chat.shell.layout_dirty = true;
                    }
                    // 拖动过程中只更新内存，松开指针或键盘调整后再落盘一次。
                    if chat.shell.layout_dirty && !ui.input().down {
                        chat.shell.layout_dirty = false;
                        let saved = chat.shell.list_width.unwrap_or(side);
                        if let Err(error) =
                            layout::write_list_width(layout::state_directory().as_deref(), saved)
                        {
                            ui.toast(error).warning();
                        }
                    }
                    return;
                }
                conversation(ui, chat, narrow);
            });
    });

    actions::confirm_remove(ui, chat);
    manage::confirm(ui, chat);
    crate::features::auto_sign::view::show(ui, chat);
    preferences::show(ui, chat);
}

fn conversation(ui: &mut Ui<'_>, chat: &mut Chat, narrow: bool) {
    ui.key("conversation", |ui| {
        if chat.main_room_index().is_some() {
            ui.column().fill().children(|ui| {
                header(ui, chat, narrow);
                windows::body(ui, chat);
            });
        } else {
            let tr = crate::app::i18n::text(ui);
            ui.column().fill().children(|ui| {
                empty_status(ui, chat);
                ui.column().fill().center().gap(10).muted().children(|ui| {
                    ui.icon(IconName::MessageCircle).size(36);
                    ui.text(tr.shell_select_room);
                });
            });
        }
    });
}

fn empty_status(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    let account = chat
        .rooms
        .get(chat.selected)
        .map(|room| room.account)
        .filter(|&account| account != 0)
        .or_else(|| chat.accounts().into_iter().next())
        .or_else(|| {
            chat.bridge
                .as_ref()
                .and_then(|bridge| bridge.first_session_account())
        })
        .unwrap_or_default();
    ui.column()
        .w_fill()
        .px(14)
        .pt(10)
        .gap(3)
        .items_end()
        .children(|ui| {
            ui.text(format!(
                "ica-native {} · {}/{}",
                crate::app::build_info::VERSION,
                std::env::consts::OS,
                std::env::consts::ARCH,
            ))
            .text_sm()
            .muted();
            if chat.bridge.is_some() {
                let connection = chat
                    .bridge
                    .as_ref()
                    .map_or("未连接", |bridge| bridge.connection(account));
                ui.text(connection).text_sm().muted();
                #[cfg(target_env = "ohos")]
                if topbar::reconnect_button(ui, chat, false) {
                    ui.request_repaint();
                }
                if let Some(bridge) = &chat.bridge {
                    if let Some((info, version)) = bridge.system_info(account) {
                        if let Some(version) = version {
                            ui.text(format_args!("Bridge {version}")).text_sm().muted();
                        }
                        if let Some(platform) = &info.platform {
                            ui.text(format_args!("服务端 {platform}")).text_sm().muted();
                        }
                        ui.row().gap(8).children(|ui| {
                            if let Some(rss) = &info.rss {
                                ui.text(format_args!("RSS {rss}")).text_sm().muted();
                            }
                            if let Some(heap) = &info.heap {
                                ui.text(format_args!("Heap {heap}")).text_sm().muted();
                            }
                        });
                        ui.row().gap(8).children(|ui| {
                            if let Some(load) = &info.load {
                                ui.text(format_args!("Load {load}")).text_sm().muted();
                            }
                            if let Some(node) = &info.server_node {
                                ui.text(format_args!("Node {node}")).text_sm().muted();
                            }
                            if let Some(clients) = info.clients {
                                ui.text(format_args!("客户端 {clients}")).text_sm().muted();
                            }
                        });
                    }
                    if let Some(protocol) = bridge.protocol_version(account) {
                        ui.text(format_args!("协议 {protocol}")).text_sm().muted();
                    }
                }
            } else {
                let mode = if chat.is_demo() {
                    tr.shell_offline_demo
                } else {
                    tr.shell_read_only
                };
                ui.text(mode).text_sm().muted();
            }
        });
}

/// 只在主聊天窗末尾处理未被部件、菜单或弹窗消费的 Esc。
pub fn escape(ui: &mut Ui<'_>, chat: &mut Chat, composing: bool) {
    let Some(index) = chat.main_room_index() else {
        return;
    };
    if !ui.window_focused()
        || composing
        || !ui.input().preedit.is_empty()
        || !ui.input().text.is_empty()
        || !ui.shortcut_pressed(Shortcut::new(Key::Escape))
        || !ui.key_pressed(Key::Escape)
    {
        return;
    }
    ui.take_key(Key::Escape);
    let room = &mut chat.rooms[index];
    if !room.lookup.dismiss() && !chat.favorites.close(ui.window()) {
        if room.selection.active() {
            room.selection.ids.clear();
        } else if room.draft.editing.is_some() || room.reply.take().is_none() {
            chat.close_main_room();
            ui.clear_focus();
        }
    }
    ui.request_repaint();
}

/// 常规列表：排除本地隐藏、群助手里的会话与正在等待移除确认的会话。
fn visible_rooms(chat: &Chat) -> Vec<usize> {
    let shell = &chat.shell;
    let account = chat.room().account;
    let reading = chat.preferences.reading();
    let mut visible: Vec<usize> = if shell.show_hidden {
        let query = shell.query.trim().to_uppercase();
        chat.rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.account == account
                    && r.hidden
                    && (!shell.unread_only || r.unread > 0)
                    && groups::matches_query(r, &query, reading.clean_group_names)
            })
            .map(|(i, _)| i)
            .collect()
    } else {
        let mut list = chat.groups.visible(
            account,
            &chat.rooms,
            &shell.query,
            shell.unread_only,
            reading,
        );
        list.retain(|&i| {
            let room = &chat.rooms[i];
            !room.hidden && !assistant::is_assistant(room)
        });
        list
    };
    visible.retain(|&i| !chat.shell.navigation.removing(&chat.rooms[i]));
    visible
}

/// 群助手分组：只收当前账号 notifyMode=2 的群聊，按当前筛选、搜索与未读条件过滤；
/// 未读筛选下只有带提及的会话才出现。
fn assistant_rooms(chat: &Chat) -> Vec<usize> {
    let shell = &chat.shell;
    if shell.show_hidden {
        return Vec::new();
    }
    let account = chat.room().account;
    let reading = chat.preferences.reading();
    let mut list = chat.groups.visible(
        account,
        &chat.rooms,
        &shell.query,
        shell.unread_only,
        reading,
    );
    list.retain(|&i| {
        let room = &chat.rooms[i];
        !room.hidden
            && assistant::is_assistant(room)
            && !chat.shell.navigation.removing(room)
            && (!shell.unread_only || assistant::mentions(room, reading.mute_all))
    });
    list
}

/// 会话导航不跳出当前账号、分组或搜索结果。避免在输入法上屏帧切房。
fn navigate(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    if !ui.window_focused()
        || !ui.input().preedit.is_empty()
        || !ui.input().text.is_empty()
        || chat.shell.removing.is_some()
    {
        return;
    }
    if manage::shortcuts(ui, chat) {
        return;
    }
    if ui.shortcut_pressed(Shortcut::command('c').shift()) {
        directory::open(chat);
        return;
    }
    let previous = ui.shortcut_pressed(Shortcut::new(Key::Tab).ctrl().shift())
        || ui.shortcut_pressed(Shortcut::new(Key::Up).alt());
    let next = ui.shortcut_pressed(Shortcut::new(Key::Tab).ctrl())
        || ui.shortcut_pressed(Shortcut::new(Key::Down).alt());
    let unread = ui.shortcut_pressed(Shortcut::command('j'));
    if !(previous || next || unread) {
        return;
    }
    let mut visible = visible_rooms(chat);
    let account = chat.room().account;
    let searching = !chat.shell.query.trim().is_empty() || chat.shell.unread_only;
    if assistant::expanded(chat, account) || searching {
        let mut rows = assistant_rooms(chat);
        rows.extend(visible);
        visible = rows;
    }
    if visible.is_empty() {
        return;
    }
    let target = if unread {
        let Some(index) = (1..=5).rev().find_map(|priority| {
            visible
                .iter()
                .copied()
                .find(|&i| chat.rooms[i].priority == priority && chat.rooms[i].unread > 0)
        }) else {
            ui.toast(tr.shell_no_unread);
            return;
        };
        index
    } else {
        let row = visible
            .iter()
            .position(|&i| chat.main_room_index() == Some(i))
            .map_or(0, |i| {
                if previous {
                    (i + visible.len() - 1) % visible.len()
                } else {
                    (i + 1) % visible.len()
                }
            });
        visible[row]
    };
    for key in [Key::Up, Key::Down, Key::Tab] {
        ui.take_key(key);
    }
    chat.shell.reveal = true;
    actions::apply(ui, chat, target, Action::Open);
}

/// 保留实际操作、故障与非静默历史补拉信息，不恢复横条或用自动提示遮住菜单。
pub fn header_notice(ui: &mut Ui<'_>, chat: &Chat) {
    let status = chat.status.as_str();
    let message = status
        .strip_prefix("账号 ")
        .and_then(|status| status.split_once(" · "))
        .map_or(status, |(_, message)| message);
    let routine = status.starts_with("只读历史库 · ")
        || matches!(
            message,
            "" | "离线演示"
                | "正在连接…"
                | "连接中"
                | "等待认证"
                | "认证成功"
                | "已连接"
                | "在线"
                | "离线"
        );
    let progress = crate::chat::history::auto_fetch::notice(chat);
    let notice = match (routine, progress) {
        (true, None) => return,
        (true, Some(progress)) => progress,
        (false, None) => status.to_owned(),
        (false, Some(progress)) => format!("{status}\n{progress}"),
    };
    if ui
        .button(&notice)
        .icon(IconName::Info)
        .icon_only()
        .ghost()
        .tooltip(&notice)
        .clicked()
    {
        ui.toast(&notice);
    }
}
