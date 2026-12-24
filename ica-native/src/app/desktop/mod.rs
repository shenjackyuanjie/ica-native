//! Windows 托盘驻留与会话窗口抖动。

#[cfg(windows)]
mod notice;
#[cfg(all(test, windows))]
mod tests;
#[cfg(windows)]
mod tray;

use crate::ica::BridgeEvent;
use crate::model::Chat;
#[cfg(any(windows, target_os = "macos"))]
use crate::model::Room;
#[cfg(any(windows, target_os = "macos"))]
use crate::preferences::Reading;
use cpui::{AppControl, Ui, Window};

#[cfg(windows)]
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Desktop {
    pub shake_until: Option<Instant>,
    /// 本帧未读总数；界面徽标和托盘提示共用这一次统计。
    #[cfg(any(windows, target_os = "macos"))]
    unread: usize,
    /// 托盘菜单要列出的未读会话；主线程算好，托盘线程只读。
    #[cfg(windows)]
    snapshot: Snapshot,
    /// 上一次统计的未读会话编号与条数，没变就不重算快照。
    #[cfg(windows)]
    signature: Vec<(i64, usize)>,
    /// 托盘里点中的会话界面键；`refresh` 接到后切过去。
    #[cfg(windows)]
    pending: Option<i64>,
    /// 系统通知里点中的身份；`refresh` 核对账号与会话后切过去。
    #[cfg(windows)]
    pending_notice: Option<notice::Notice>,
    /// 最近一帧界面拿到的文案表；系统通知的正文按它取词。
    #[cfg(windows)]
    text: Option<&'static crate::app::i18n::Text>,
    /// 应用已上锁：不弹系统通知，托盘不保留也不刷新任何会话摘要。
    #[cfg(windows)]
    locked: bool,
    /// 主窗最近一帧是否聚焦。
    #[cfg(windows)]
    focused: bool,
    /// 主窗当前是否可见（含最小化）。
    #[cfg(windows)]
    shown: bool,
    /// 主窗当前是否最小化。
    #[cfg(windows)]
    minimized: bool,
    /// 每个会话已提醒过的最后一条消息，重放不二次弹窗。
    #[cfg(windows)]
    notified: HashMap<i64, u64>,
    /// 用户关闭了主窗口，等 `update` 把它藏进托盘。
    #[cfg(windows)]
    hide_on_close: bool,
    /// 托盘图标被点击时用它唤醒应用。
    #[cfg(windows)]
    waker: Option<cpui::Waker>,
    /// 托盘图标；`None` 表示没有可用的后台入口。
    #[cfg(windows)]
    tray: Option<tray::Tray>,
    /// 注册失败后不再重试，关闭主窗口直接退出。
    #[cfg(windows)]
    failed: bool,
    /// 托盘菜单文案，跟随界面语言。
    #[cfg(windows)]
    labels: tray::Labels,
}

impl Desktop {
    /// 返回托盘的退出请求，由宿主先落盘再退出。
    pub fn update(&mut self, app: &mut AppControl<'_>) -> bool {
        #[cfg(windows)]
        {
            if self.tray.as_ref().is_some_and(tray::Tray::take_quit) {
                return true;
            }
            self.tray_update(app);
        }
        #[cfg(not(windows))]
        let _ = app;
        false
    }

    /// 同步锁屏状态：上锁立即清掉气泡与托盘里的会话摘要，解锁后下一次 `refresh` 按正常门槛重建。
    pub fn set_locked(&mut self, locked: bool) {
        #[cfg(windows)]
        {
            if self.locked == locked {
                return;
            }
            self.locked = locked;
            if locked {
                // 锁定页画的不是聊天界面，聚焦标记先当后台处理。
                self.focused = false;
                self.clear_private();
            }
        }
        #[cfg(not(windows))]
        let _ = locked;
    }

    /// 清空托盘气泡、菜单摘要与提示数字，并丢掉还没落地的托盘点选；锁定期间反复调用也安全。
    #[cfg(windows)]
    fn clear_private(&mut self) {
        self.pending = None;
        self.pending_notice = None;
        self.unread = 0;
        self.signature.clear();
        self.snapshot = Snapshot::default();
        if let Some(tray) = &self.tray {
            tray.set_unread(&self.snapshot);
            tray.set_tip(None);
            tray.clear_notice();
        }
    }

    /// 关闭主窗口时按偏好留在托盘；其他窗口和 `quit_on_close` 照常关闭。
    pub fn close_requested(&mut self, window: Window, quit_on_close: bool) -> bool {
        #[cfg(windows)]
        {
            let icon = self.tray.as_ref().is_some_and(tray::Tray::icon_visible);
            if stays_in_tray(window, quit_on_close, icon)
                && let Some(waker) = &self.waker
            {
                self.hide_on_close = true;
                waker.wake();
                return false;
            }
        }
        #[cfg(not(windows))]
        let _ = (window, quit_on_close);
        true
    }

    /// 主窗每帧同步托盘：菜单文案、图标开关和唤醒器。
    #[cfg(windows)]
    pub fn integrate(&mut self, ui: &mut Ui<'_>, live: bool) {
        let tr = crate::app::i18n::text(ui);
        self.text = Some(tr);
        self.focused = ui.window_focused();
        // 单元测试跑模拟 Bridge，不注册真实的系统托盘。
        if cfg!(test) {
            return;
        }
        let labels = tray::Labels {
            open: tr.tray_open,
            quit: tr.tray_quit,
            unread: tr.tray_unread,
            empty: tr.tray_no_unread,
            more: tr.unread_chats_suffix,
        };
        self.waker.get_or_insert_with(|| ui.waker());
        // 真实 Bridge 有可用房间就常驻图标：菜单、后台入口与系统通知都挂靠它。
        // quit_on_close 只管点 X 是隐藏还是退出，不再摘图标。
        let want = live;
        if let Some(tray) = &self.tray {
            if self.labels != labels {
                tray.set_labels(labels);
            }
            tray.set_enabled(want);
        } else if want && !self.failed {
            // 注册失败就没有后台入口：关闭主窗口时正常退出。
            match tray::Tray::start(ui.waker(), labels, crate::app::startup::icon()) {
                Some(tray) => {
                    // 建好就带上当前未读，别等下一次变化才有数字。
                    tray.set_unread(&self.snapshot);
                    self.tray = Some(tray);
                }
                None => self.failed = true,
            }
        }
        self.labels = labels;
    }

    /// 落地隐藏/恢复请求，并保证隐藏期间一定有托盘入口。
    #[cfg(windows)]
    fn tray_update(&mut self, app: &mut AppControl<'_>) {
        let icon = self.tray.as_ref().is_some_and(tray::Tray::icon_visible);
        let hidden = !app.is_window_visible(Window::MAIN);
        self.shown = !hidden;
        self.minimized = app.is_window_minimized(Window::MAIN);
        match std::mem::take(&mut self.hide_on_close) && icon {
            true => app.hide_window(Window::MAIN),
            // 图标丢了就不许留在后台。
            false if hidden && !icon => app.show_window(Window::MAIN),
            false => {}
        }
        if self.locked {
            // 锁定期间不响应托盘里的会话与通知，也不把主窗叫到前台。
            self.pending = None;
            self.pending_notice = None;
            if let Some(tray) = &self.tray {
                let _ = tray.take_room();
                let _ = tray.take_notice();
            }
            return;
        }
        // 藏在后台或最小化时才叫回主窗；已在前台的可见窗口不动它。
        let recall = hidden || self.minimized;
        if let Some(id) = self.tray.as_ref().and_then(tray::Tray::take_room) {
            self.pending = Some(id);
            if recall {
                app.focus_window(Window::MAIN);
            }
        }
        if let Some(notice) = self.tray.as_ref().and_then(tray::Tray::take_notice) {
            self.pending_notice = Some(notice);
            if recall {
                app.focus_window(Window::MAIN);
            }
        }
        if self.tray.as_ref().is_some_and(tray::Tray::take_reopen) {
            app.focus_window(Window::MAIN);
        }
    }

    /// 托盘提示只显示未读数字：0 表示偏好关闭或没有未读，恢复品牌名。
    #[cfg(windows)]
    fn tray_tip(&mut self, unread: usize) {
        if let Some(tray) = &self.tray {
            tray.set_tip(u32::try_from(unread).ok().filter(|count| *count > 0));
        }
    }

    pub fn reset(&mut self, _account: usize, _removed: bool) {}

    pub fn trigger_shake(&mut self) {
        self.shake_until = Some(Instant::now() + Duration::from_millis(450));
    }

    pub fn shake_offset(&mut self, ui: &mut Ui<'_>, reduce_motion: bool) -> f32 {
        if reduce_motion {
            self.shake_until = None;
            return 0.0;
        }
        let Some(until) = self.shake_until else {
            return 0.0;
        };
        let now = Instant::now();
        if now >= until {
            self.shake_until = None;
            return 0.0;
        }
        ui.request_repaint_after(Duration::from_millis(24));
        let rem = until.saturating_duration_since(now).as_millis() as f32;
        (rem / 24.0).sin() * 6.0
    }
}

/// 关闭主窗口后是否留在托盘：仅主窗、偏好要求驻留、且托盘图标已在托盘里。
#[cfg(windows)]
fn stays_in_tray(window: Window, quit_on_close: bool, icon: bool) -> bool {
    window == Window::MAIN && !quit_on_close && icon
}

/// 实时来信：按与前台提醒同一道门槛决定要不要弹系统通知，点通知再按身份恢复会话。
pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    #[cfg(windows)]
    {
        use chrono::Timelike as _;
        let hour = chrono::Local::now().hour();
        if let Some(text) = notice::draft(chat, uin, event, hour)
            && let Some(tray) = &chat.desktop.tray
        {
            tray.notify(&text.title, &text.body, text.notice);
        }
    }
    #[cfg(not(windows))]
    let _ = (chat, uin, event);
}

/// 托盘菜单最多逐条列出的未读会话数。
#[cfg(windows)]
pub const TRAY_ROOMS: usize = 9;

/// 托盘菜单里的一条未读会话：名字和编号都由主线程算好，托盘线程不碰 `Chat`。
#[cfg(windows)]
#[derive(Clone, PartialEq, Eq)]
pub struct Unread {
    /// 会话界面键；点击后按它找回当前下标。
    pub id: i64,
    /// 菜单里显示的名字，已按偏好清理群名。
    pub name: String,
    /// 该会话的未读消息数。
    pub unread: usize,
}

/// 托盘未读快照：标题用总数，逐条最多 `TRAY_ROOMS` 条，其余只计数。
#[cfg(windows)]
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub total: usize,
    pub rooms: Vec<Unread>,
    pub more: usize,
}

/// 未读统计：徽标总数与托盘菜单共用一次扫描，没变化就不重建快照。
pub fn refresh(chat: &mut Chat) {
    #[cfg(windows)]
    {
        if chat.desktop.locked {
            chat.desktop.clear_private();
            return;
        }
        if let Some(id) = chat.desktop.pending.take() {
            open_room(chat, id);
        }
        if let Some(notice) = chat.desktop.pending_notice.take() {
            notice::open_notice(chat, notice);
        }
        let reading = chat.preferences.committed_reading();
        // 徽标关掉时连账号列表都不整理。
        let accounts = if reading.show_unread_badge {
            chat.accounts()
        } else {
            Vec::new()
        };
        let total = unread_total(&chat.rooms, &accounts, reading, chat.groups.count_messages);
        let signature = signature(&chat.rooms, &accounts, reading);
        if total == chat.desktop.unread && signature == chat.desktop.signature {
            return;
        }
        chat.desktop.unread = total;
        chat.desktop.snapshot = unread_snapshot(&chat.rooms, &accounts, reading, total);
        chat.desktop.signature = signature;
        chat.desktop.tray_tip(total);
        if let Some(tray) = &chat.desktop.tray {
            tray.set_unread(&chat.desktop.snapshot);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let reading = chat.preferences.committed_reading();
        let accounts = if reading.show_unread_badge {
            chat.accounts()
        } else {
            Vec::new()
        };
        chat.desktop.unread =
            unread_total(&chat.rooms, &accounts, reading, chat.groups.count_messages);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = chat;
}

/// 会话是否计入未读沿用分组徽标的门槛规则；单位跟随分组设置，不重算群归属。
#[cfg(any(windows, target_os = "macos"))]
fn unread_total(
    rooms: &[Room],
    accounts: &[usize],
    reading: Reading,
    count_messages: bool,
) -> usize {
    if !reading.show_unread_badge {
        return 0;
    }
    rooms
        .iter()
        .filter(|room| accounts.contains(&room.account) && counts_unread(room, reading))
        .fold(0usize, |total, room| {
            total.saturating_add(if count_messages { room.unread } else { 1 })
        })
}

/// 会话是否计入托盘未读：与列表、群助手、导航栏共用同一套通知模式谓词。
#[cfg(any(windows, target_os = "macos"))]
fn counts_unread(room: &Room, reading: Reading) -> bool {
    crate::chat::shell::assistant::counts_unread(room, reading)
}

/// 未读会话签名：按 `rooms` 原顺序记下编号与条数，用来判断快照要不要重算。
#[cfg(windows)]
fn signature(rooms: &[Room], accounts: &[usize], reading: Reading) -> Vec<(i64, usize)> {
    rooms
        .iter()
        .filter(|room| accounts.contains(&room.account) && counts_unread(room, reading))
        .map(|room| (room.id, room.unread))
        .collect()
}

/// 未读会话快照：排序与会话列表一致，超出上限的只留计数。
#[cfg(windows)]
fn unread_snapshot(rooms: &[Room], accounts: &[usize], reading: Reading, total: usize) -> Snapshot {
    let mut unread: Vec<_> = rooms
        .iter()
        .filter(|room| accounts.contains(&room.account) && counts_unread(room, reading))
        .collect();
    // 置顶在前且仍按时间；非置顶组在开关打开后按通知级别排序。
    unread.sort_by_key(|room| {
        let priority = if reading.sort_priority && !room.pinned {
            room.priority
        } else {
            0
        };
        (
            !room.pinned,
            std::cmp::Reverse(priority),
            std::cmp::Reverse(room.activity_ms),
        )
    });
    let more = unread.len().saturating_sub(TRAY_ROOMS);
    let rooms = unread
        .into_iter()
        .take(TRAY_ROOMS)
        .map(|room| Unread {
            id: room.id,
            name: crate::chat::groups::room_name(room, reading.clean_group_names).into_owned(),
            unread: room.unread,
        })
        .collect();
    Snapshot { total, rooms, more }
}

/// 托盘点选会话：按界面键找回当前下标并退出窄屏列表；会话已不在就静默忽略。
#[cfg(windows)]
pub fn open_room(chat: &mut Chat, id: i64) {
    let Some(index) = chat.rooms.iter().position(|room| room.id == id) else {
        return;
    };
    chat.shell.list_open = false;
    chat.select(index);
}

/// 任务栏与 Dock 徽标跟着未读总数走；`0` 表示偏好关闭或已清空。
/// 任务栏按钮只放得下两个字符，九十九以上统一显示 99+；托盘提示仍给完整数字。
#[cfg(any(windows, target_os = "macos"))]
fn badge(ui: &mut Ui<'_>, unread: usize) {
    if unread == 0 {
        ui.clear_badge();
    } else if unread > 99 {
        ui.set_badge("99+");
    } else {
        ui.set_badge(unread);
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    #[cfg(windows)]
    if ui.window() == Window::MAIN {
        let live = chat.bridge.is_some() && chat.rooms.iter().any(|room| room.account != 0);
        chat.desktop.integrate(ui, live);
    }
    #[cfg(any(windows, target_os = "macos"))]
    if ui.window() == Window::MAIN {
        badge(ui, chat.desktop.unread);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = (ui, chat);
}
