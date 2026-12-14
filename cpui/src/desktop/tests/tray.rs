use cpui::Window;

use crate::desktop::{stays_in_tray, unread_total};
use crate::model::Room;
use crate::preferences::Reading;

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
    let badges = Reading {
        show_unread_badge: true,
        ..Reading::default()
    };
    let connected = || accounts.to_vec();
    assert_eq!(unread_total(&rooms, connected, badges, false), 4);
    assert_eq!(unread_total(&rooms, connected, badges, true), 24);
    let muted_all = Reading {
        mute_all: true,
        ..badges
    };
    assert_eq!(unread_total(&rooms, connected, muted_all, false), 3);
    assert_eq!(unread_total(&rooms, connected, muted_all, true), 16);
    // 徽标关掉即清零。
    assert_eq!(unread_total(&rooms, connected, Reading::default(), true), 0);
}
