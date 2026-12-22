use super::super::{Alerts, Reading, Settings, SettingsExt};
use crate::model::Room;

#[test]
fn alerts_respect_scope_priority_muting_and_overnight_quiet_hours() {
    let direct = Settings {
        alerts: Alerts::Direct,
        quiet_nights: true,
        ..Settings::default()
    };
    let private = Room {
        priority: 3,
        ..Room::default()
    };
    let group = Room {
        group: true,
        priority: 3,
        ..Room::default()
    };
    let muted = Room {
        muted: true,
        priority: 3,
        ..Room::default()
    };
    let below = Room {
        priority: 2,
        muted: true,
        ..Room::default()
    };
    assert!(direct.allows_alert(&private, 8));
    assert!(!direct.allows_alert(&group, 8));
    assert!(!direct.allows_alert(&muted, 8));
    assert!(!direct.allows_alert(&below, 8));
    assert!(!direct.allows_alert(&private, 22));
    assert!(!direct.allows_alert(&private, 7));

    let all = Settings {
        alerts: Alerts::All,
        ..Settings::default()
    };
    let normal = Room {
        priority: 3,
        ..Room::default()
    };
    let important = Room {
        priority: 4,
        ..Room::default()
    };
    let mentioned = Room {
        priority: 3,
        at_me: true,
        ..Room::default()
    };
    assert!(all.allows_alert(&normal, 12));
    assert!(all.allows_alert(&important, 12));
    let raised = Settings {
        reading: Reading {
            notify_level: 4,
            ..Reading::default()
        },
        ..all
    };
    assert!(!raised.allows_alert(&normal, 12));
    assert!(raised.allows_alert(&important, 12));
    // @ 只给分组计数例外，不影响提醒，也不穿透优先级门槛。
    assert!(!raised.allows_alert(&mentioned, 12));
}

/// 会话级通知模式进入提醒门槛：按 Bridge 真实下发（仅提及/屏蔽映射 priority=1、muted=true）验证。
/// 屏蔽永不提醒；仅提及认 @我 与未被静音统计的 @全体，派生出的 muted 不挡提醒；普通会话显式静音仍压住。

#[test]
fn room_notify_modes_gate_alerts_like_the_room_list() {
    let prefs = Settings {
        alerts: Alerts::All,
        ..Settings::default()
    };
    let group = |notify_mode, priority, at_me, at_all, muted| Room {
        group: true,
        notify_mode,
        priority,
        at_me,
        at_all,
        muted,
        ..Room::default()
    };
    // 与 Icalingua Bridge notifyModeToPriority 一致：mode2/3 都是 priority=1、muted=true。
    let blocked = group(3, 1, true, false, true);
    let assistant = group(2, 1, false, false, true);
    let mention = group(2, 1, true, false, true);
    let all = group(2, 1, false, true, true);
    assert!(!prefs.allows_alert(&blocked, 12));
    assert!(!prefs.allows_alert(&assistant, 12));
    assert!(
        prefs.allows_alert(&mention, 12),
        "仅提及的 muted 是协议派生值，@我 仍要提醒"
    );
    assert!(
        prefs.allows_alert(&all, 12),
        "仅提及的 @全体 在未禁用 @全体 统计时同样提醒"
    );
    let disable_at_all = Settings {
        reading: Reading {
            mute_all: true,
            ..Reading::default()
        },
        alerts: Alerts::All,
        ..Settings::default()
    };
    assert!(!disable_at_all.allows_alert(&all, 12));
    assert!(
        disable_at_all.allows_alert(&mention, 12),
        "禁用 @全体 后 @我 仍提醒"
    );
    let direct = Settings {
        alerts: Alerts::Direct,
        ..Settings::default()
    };
    assert!(!direct.allows_alert(&mention, 12));
    let quiet = Settings {
        alerts: Alerts::All,
        quiet_nights: true,
        ..Settings::default()
    };
    assert!(!quiet.allows_alert(&mention, 23));
    // 用户明确免打扰的普通会话：即使 @我 也不提醒。
    let explicit_mute = group(1, 1, true, false, true);
    assert!(!prefs.allows_alert(&explicit_mute, 12));
}
