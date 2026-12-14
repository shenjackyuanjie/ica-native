mod notice;

use cpui::Window;

use crate::app::desktop::{TRAY_ROOMS, open_room, stays_in_tray, unread_snapshot, unread_total};
use crate::model::{Chat, Room};
use crate::preferences::Reading;

/// 一条会话：`unread` 条未读，`activity` 是相对活跃时间。
fn room(id: i64, account: usize, unread: usize, priority: u8, pinned: bool, activity: i64) -> Room {
    Room {
        id,
        account,
        unread,
        priority,
        pinned,
        activity_ms: activity,
        ..Room::default()
    }
}

fn badges() -> Reading {
    Reading {
        show_unread_badge: true,
        ..Reading::default()
    }
}

/// 关闭主窗口后驻留托盘的条件：偏好允许、图标已在托盘、且关的是主窗口。
#[test]
fn main_window_stays_in_tray_only_with_an_icon_and_the_tray_preference() {
    assert!(stays_in_tray(Window::MAIN, false, true));
    assert!(!stays_in_tray(Window::MAIN, true, true));
    assert!(!stays_in_tray(Window::MAIN, false, false));
    assert!(!stays_in_tray(Window::named("chat"), false, true));
}

/// 未读总数只算已连接账号里达到通知门槛的非隐藏会话，单位跟随分组设置。
#[test]
fn unread_total_follows_notification_threshold_and_group_units() {
    let rooms = [
        Room {
            account: 1,
            unread: 4,
            priority: 3,
            ..Room::default()
        },
        Room {
            account: 2,
            unread: 5,
            priority: 3,
            ..Room::default()
        },
        // 低于通知门槛（3）且没有 @ 我。
        Room {
            account: 1,
            unread: 2,
            priority: 1,
            ..Room::default()
        },
        Room {
            account: 1,
            unread: 6,
            priority: 3,
            hidden: true,
            ..Room::default()
        },
        Room {
            account: 1,
            unread: 7,
            priority: 1,
            at_me: true,
            ..Room::default()
        },
        Room {
            account: 1,
            unread: 8,
            priority: 1,
            at_all: true,
            ..Room::default()
        },
        // 已读不算；未连接账号不算。
        Room {
            account: 1,
            unread: 0,
            priority: 5,
            ..Room::default()
        },
        Room {
            account: 3,
            unread: 9,
            priority: 3,
            ..Room::default()
        },
    ];
    let accounts = [1, 2];
    let badges = badges();
    assert_eq!(unread_total(&rooms, &accounts, badges, false), 4);
    assert_eq!(unread_total(&rooms, &accounts, badges, true), 24);
    let muted_all = Reading {
        mute_all: true,
        ..badges
    };
    assert_eq!(unread_total(&rooms, &accounts, muted_all, false), 3);
    assert_eq!(unread_total(&rooms, &accounts, muted_all, true), 16);
    // 徽标关掉即清零。
    assert_eq!(unread_total(&rooms, &accounts, Reading::default(), true), 0);
}

/// 托盘菜单按会话列表的规则筛未读：置顶在前，其余按通知优先级或时间。
#[test]
fn tray_menu_lists_unread_rooms_in_chat_list_order() {
    let rooms = [
        room(1, 0, 5, 3, false, 10),
        room(2, 0, 2, 5, false, 20),
        room(3, 0, 0, 5, false, 30),
        room(4, 0, 4, 3, false, 40),
        // 低于通知门槛。
        room(5, 0, 1, 1, false, 50),
        Room {
            hidden: true,
            ..room(6, 0, 3, 3, false, 60)
        },
        // 未连接账号。
        room(7, 9, 3, 3, false, 70),
        // 置顶。
        room(8, 0, 1, 3, true, 5),
    ];
    let accounts = [0];
    let order = |reading| -> Vec<i64> {
        unread_snapshot(&rooms, &accounts, reading, 0)
            .rooms
            .iter()
            .map(|room| room.id)
            .collect()
    };
    assert_eq!(order(badges()), [8, 4, 2, 1]);
    let priority = Reading {
        sort_priority: true,
        ..badges()
    };
    assert_eq!(order(priority), [8, 2, 4, 1]);
}

/// 超过上限只报数：菜单最多 `TRAY_ROOMS` 条，其余折算成剩下的会话数。
#[test]
fn tray_menu_caps_rooms_and_counts_the_rest() {
    let rooms: Vec<_> = (0..12).map(|i| room(i + 1, 0, 1, 3, false, i)).collect();
    let snapshot = unread_snapshot(&rooms, &[0], badges(), 12);
    assert_eq!(snapshot.rooms.len(), TRAY_ROOMS);
    assert_eq!(snapshot.more, 3);
    // 最新的一条排在第一位。
    assert_eq!(snapshot.rooms[0].id, 12);
}

/// 托盘点选会话：选中它并退出窄屏列表；会话已不在就静默忽略。
#[test]
fn tray_click_selects_the_room_and_ignores_a_removed_one() {
    let mut chat = Chat::connecting();
    chat.rooms = vec![room(7, 0, 1, 3, false, 0), room(9, 0, 0, 3, false, 0)];
    chat.shell.list_open = true;
    open_room(&mut chat, 9);
    assert_eq!(chat.selected, 1);
    assert!(!chat.shell.list_open);
    chat.shell.list_open = true;
    open_room(&mut chat, 404);
    assert_eq!(chat.selected, 1);
    assert!(chat.shell.list_open);
}

/// 托盘未读与提示数字跟会话通知模式对齐：屏蔽的群不计入，仅提及的群只有提及时才计。
#[test]
fn tray_unread_follows_room_notify_modes() {
    // 按真实 Bridge 下发：仅提及与屏蔽都映射 priority=1、muted=true（派生免打扰）。
    let group = |id, unread, notify_mode, at_me, at_all| Room {
        id,
        account: 0,
        unread,
        priority: if notify_mode == 1 { 3 } else { 1 },
        muted: notify_mode != 1,
        at_me,
        at_all,
        group: true,
        notify_mode,
        ..Room::default()
    };
    let rooms = [
        group(1, 4, 3, true, false),
        group(2, 3, 2, false, false),
        group(3, 2, 2, true, false),
        group(4, 1, 1, false, false),
        group(5, 2, 2, false, true),
    ];
    let accounts = [0];
    let badges = badges();
    assert_eq!(unread_total(&rooms, &accounts, badges, false), 3);
    assert_eq!(unread_total(&rooms, &accounts, badges, true), 5);
    let ids: Vec<_> = unread_snapshot(&rooms, &accounts, badges, 5)
        .rooms
        .iter()
        .map(|room| room.id)
        .collect();
    assert_eq!(ids, [3, 4, 5]);
    // 禁用 @全体 后，仅提及只保留 @我 的会话计数。
    let quiet = Reading {
        mute_all: true,
        ..badges
    };
    assert_eq!(unread_total(&rooms, &accounts, quiet, false), 2);
    assert_eq!(unread_total(&rooms, &accounts, quiet, true), 3);
}
