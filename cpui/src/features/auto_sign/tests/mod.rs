//! 选群、抖动取值与任务推进；只通过内存命令通道验证，不连真实 Bridge。

use crate::bridge::Bridge;
use crate::features::auto_sign::{AutoSignMode, sample_delay, select, start, tick};
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Room};
use serde_json::{Value, json};
use std::time::Instant;
use tokio::sync::mpsc::UnboundedReceiver;

fn group(id: i64, account: usize, name: &str, activity_ms: i64) -> Room {
    Room {
        id,
        remote_id: -id,
        account,
        name: name.into(),
        group: true,
        activity_ms,
        ..Default::default()
    }
}

#[test]
fn select_takes_groups_of_one_account_and_orders_hot_mode_by_activity() {
    let mut chat = Chat::connecting();
    // 夹具故意打乱活跃度：Hot 模式的顺序必须由代码排出来，不能靠输入本来就有序。
    chat.rooms = vec![
        group(3, 1, "热群", 9_000_000),
        group(1, 1, "旧群", 100),
        Room {
            id: 2,
            remote_id: 88,
            account: 1,
            name: "好友".into(),
            activity_ms: 9_900_000,
            ..Default::default()
        },
        group(4, 1, "次热群", 8_000_000),
        group(6, 1, "边界群", 6_400_000),
        group(7, 1, "过期群", 6_399_999),
        group(5, 2, "别的账号", 9_500_000),
    ];
    let now = 10_000_000;

    // 所有群：只按会话顺序保留当前账号的群，私聊与其他账号都被排除。
    let all: Vec<_> = select(&chat, 1, AutoSignMode::All, 12, now)
        .into_iter()
        .map(|room| room.room_name)
        .collect();
    assert_eq!(all, ["热群", "旧群", "次热群", "边界群", "过期群"]);

    // 1 小时窗口的 cutoff 是 6_400_000：恰好相等保留，早一毫秒排除，再按活跃倒序。
    let hot: Vec<_> = select(&chat, 1, AutoSignMode::Hot, 1, now)
        .into_iter()
        .map(|room| room.room_name)
        .collect();
    assert_eq!(hot, ["热群", "次热群", "边界群"]);
}

#[test]
fn sampled_delay_stays_within_the_configured_range() {
    for seed in 0..256u64 {
        let delay = sample_delay(2.0, 3.0, seed);
        assert!((2.0..=3.0).contains(&delay), "seed {seed} 得到 {delay}");
    }
    // 同一区间不能退化成常量，否则请求会挤在同一毫秒。
    let first = sample_delay(2.0, 3.0, 1);
    let second = sample_delay(2.0, 3.0, 2);
    assert!((2.0..=3.0).contains(&first) && (2.0..=3.0).contains(&second));
    assert!(
        (second - first).abs() > f64::EPSILON,
        "相邻种子应给出不同间隔"
    );
    // 上下限相同、传反或非有限值都要能用。
    assert!((sample_delay(1.5, 1.5, 7) - 1.5).abs() < f64::EPSILON);
    assert!((1.0..=3.0).contains(&sample_delay(3.0, 1.0, 9)));
    assert!((2.0..=3.0).contains(&sample_delay(f64::NAN, 3.0, 11)));
}

fn pump(chat: &mut Chat) {
    let mut bridge = chat.bridge.take().expect("夹具保留连接");
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    chat.bridge = Some(bridge);
    chat.route_updates();
}

fn inject(chat: &mut Chat, account: usize, name: &str, data: Value) {
    chat.bridge
        .as_ref()
        .expect("夹具保留连接")
        .inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    pump(chat);
}

/// 一个已确认身份的账号，挂两个群。
fn fixture() -> (Chat, Vec<UnboundedReceiver<IcaCommand>>) {
    let (bridge, mut commands) = Bridge::simulated(1);
    let mut chat = Chat::new(Some(bridge));
    inject(
        &mut chat,
        1,
        "onlineData",
        json!([{"uin": 101, "online": true}]),
    );
    inject(
        &mut chat,
        1,
        "setAllRooms",
        json!([[
            {"roomId": -7, "roomName": "示例群", "priority": 3, "index": 0, "utime": 1, "unreadCount": 0, "lastMessage": {}},
            {"roomId": -8, "roomName": "另一个群", "priority": 3, "index": 0, "utime": 1, "unreadCount": 0, "lastMessage": {}}
        ]]),
    );
    while commands[0].try_recv().is_ok() {}
    (chat, commands)
}

#[test]
fn offline_demo_refuses_to_start_and_says_why() {
    let mut chat = Chat::new(None);
    let error = start(&mut chat).expect_err("离线演示不能开始签到");
    assert!(!chat.auto_sign.running);
    assert!(error.contains("离线"), "错误文案应说明离线原因：{error}");
    assert!(chat.auto_sign.message.contains("离线"));
}

#[test]
fn stopping_the_task_sends_no_more_commands() {
    let (mut chat, mut commands) = fixture();
    start(&mut chat).expect("在线状态可以开始");
    assert!(chat.auto_sign.running);
    tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendGroupSign { room_id: -7 })
    ));

    chat.auto_sign.stop("用户停止");
    // 即使把下一次时间强行拉到当前，停止后也不能再发。
    chat.auto_sign.next_tick_at = Some(Instant::now());
    tick(&mut chat);
    tick(&mut chat);
    assert!(commands[0].try_recv().is_err(), "停止后不应再发送签到命令");
    assert!(!chat.auto_sign.running);
    assert!(chat.auto_sign.message.contains("已停止"));
}
/// 推进必须受排定的间隔约束：每帧都发会让整批请求挤在一起触发限流。
#[test]
fn tick_waits_for_the_scheduled_interval_before_sending_again() {
    let (mut chat, mut commands) = fixture();
    start(&mut chat).expect("在线状态可以开始");
    tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendGroupSign { room_id: -7 })
    ));
    // 第一群之后已经排定下一次，默认间隔在 2 秒以上，连跑两帧都不该再发。
    tick(&mut chat);
    tick(&mut chat);
    assert!(commands[0].try_recv().is_err(), "间隔未到不应继续发送");
    // 把下一次提前到当下，才允许处理队列里的第二个群。
    chat.auto_sign.next_tick_at = Some(Instant::now());
    tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendGroupSign { room_id: -8 })
    ));
    // 队列用尽即收尾：不再运行、没有下一次、处理数与总数一致，再 tick 也不发。
    assert!(!chat.auto_sign.running);
    assert!(chat.auto_sign.next_wait().is_none());
    assert_eq!(chat.auto_sign.done(), chat.auto_sign.total());
    tick(&mut chat);
    assert!(commands[0].try_recv().is_err());
}

/// 任务跟着启动时的账号走，切到别的会话不会改变推进目标。
#[test]
fn task_keeps_its_queue_when_the_selected_room_changes() {
    let (mut chat, mut commands) = fixture();
    start(&mut chat).expect("在线状态可以开始");
    tick(&mut chat);
    let _ = commands[0].try_recv();
    chat.selected = 1;
    chat.auto_sign.next_tick_at = Some(Instant::now());
    tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendGroupSign { room_id: -8 })
    ));
}
