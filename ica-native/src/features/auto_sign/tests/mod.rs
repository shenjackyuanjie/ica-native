//! 选群、抖动取值与任务推进；只通过内存命令通道验证，不连真实 Bridge。

use crate::App;
use crate::bridge::Bridge;
use crate::features::auto_sign::{AutoSignMode, select, start, tick};
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Room};
use cpui::{Key, Window};
use cpui_test::{Harness, Role, Setup};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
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

/// 与 `fixture` 相同的账号，另加第三个群，用来观察第二群之后的重新排期。
fn three_group_fixture() -> (Chat, Vec<UnboundedReceiver<IcaCommand>>) {
    let (mut chat, mut commands) = fixture();
    inject(
        &mut chat,
        1,
        "setAllRooms",
        json!([[
            {"roomId": -7, "roomName": "示例群", "priority": 3, "index": 0, "utime": 1, "unreadCount": 0, "lastMessage": {}},
            {"roomId": -8, "roomName": "另一个群", "priority": 3, "index": 0, "utime": 1, "unreadCount": 0, "lastMessage": {}},
            {"roomId": -9, "roomName": "第三个群", "priority": 3, "index": 0, "utime": 1, "unreadCount": 0, "lastMessage": {}}
        ]]),
    );
    while commands[0].try_recv().is_ok() {}
    (chat, commands)
}

#[test]
fn stopping_the_task_sends_no_more_commands() {
    let mut offline = Chat::new(None);
    let error = start(&mut offline).expect_err("离线演示不能开始签到");
    assert!(!offline.auto_sign.running);
    assert!(error.contains("离线"), "错误文案应说明离线原因：{error}");
    assert!(offline.auto_sign.message.contains("离线"));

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
    // 切到别的会话不改变任务账号与队列，下一次仍按原账号继续第二个群。
    chat.selected = 1;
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

/// 运行中改间隔范围不能停任务：当前倒计时保持，之后每次排期按新范围采样。
#[test]
fn changing_delay_range_while_running_applies_to_the_next_scheduled_wait() {
    let (mut chat, mut commands) = three_group_fixture();
    start(&mut chat).expect("在线状态可以开始");
    tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendGroupSign { room_id: -7 })
    ));
    assert!(chat.auto_sign.running);
    let original = chat.auto_sign.next_tick_at.expect("首群之后已排定下一次");
    assert!(
        chat.auto_sign.next_wait().expect("仍在倒计时") >= Duration::from_millis(1500),
        "默认范围 2–3 秒"
    );

    // 颠倒的端点按升序保存并对齐步进；任务不停止，已经排好的倒计时保持。
    chat.auto_sign.set_delay_range(0.4, 0.1);
    assert!(chat.auto_sign.running);
    assert_eq!(chat.auto_sign.next_tick_at, Some(original));
    assert!((chat.auto_sign.min_delay_seconds - 0.1).abs() < 1e-9);
    assert!((chat.auto_sign.max_delay_seconds - 0.4).abs() < 1e-9);

    // 推进到第二群时按新范围重新采样：下一次排期明显短于原来的 2–3 秒。
    chat.auto_sign.next_tick_at = Some(Instant::now());
    let before_tick = Instant::now();
    tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendGroupSign { room_id: -8 })
    ));
    assert!(chat.auto_sign.running, "队列还剩第三个群，任务应继续");
    let scheduled = chat.auto_sign.next_tick_at.expect("第二群之后已重新排期");
    let wait = scheduled.saturating_duration_since(before_tick);
    assert!(wait >= Duration::from_millis(100), "新下限应生效：{wait:?}");
    assert!(
        wait < Duration::from_millis(1000),
        "应落在 0.1–0.4 秒内：{wait:?}"
    );

    chat.auto_sign.next_tick_at = Some(Instant::now());
    tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendGroupSign { room_id: -9 })
    ));
    assert!(!chat.auto_sign.running);
}

fn crowded_fixture() -> (Chat, Vec<UnboundedReceiver<IcaCommand>>) {
    let (mut chat, mut commands) = fixture();
    let rooms: Vec<Value> = (1..=782_i64)
        .map(|index| {
            json!({
                "roomId": -(1000 + index),
                "roomName": format!("测试群 {index}"),
                "priority": 3,
                "index": 0,
                "utime": 1,
                "unreadCount": 0,
                "lastMessage": {}
            })
        })
        .collect();
    inject(&mut chat, 1, "setAllRooms", json!([rooms]));
    while commands[0].try_recv().is_ok() {}
    (chat, commands)
}

/// Harness 只画帧；签到推进与状态同步在 App::update 里，按真实主循环调用一次。
fn update(h: &mut Harness<App>) {
    cpui::doctest::update(|control| cpui::App::update(&mut h.app, control));
}

#[test]
fn popped_out_sign_panel_keeps_the_original_account_and_progress() {
    let (bridge, mut commands) = Bridge::simulated(2);
    let mut chat = Chat::new(Some(bridge));
    for account in [1, 2] {
        inject(
            &mut chat,
            account,
            "onlineData",
            json!([{"uin": 100 + account, "online": true}]),
        );
        // 两个账号都有同一组远端群号；错用当前选中账号时，派发仍可能成功。
        let rooms = [-7, -8, -9].map(|id| {
            json!({
                "roomId": id, "roomName": format!("群 {id}"), "priority": 3,
                "index": 0, "utime": 1, "unreadCount": 0, "lastMessage": {}
            })
        });
        inject(&mut chat, account, "setAllRooms", json!([rooms]));
    }
    chat.selected = chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .unwrap();
    chat.auto_sign.set_delay_range(10.0, 10.0);
    let mut h = Harness::with(
        Setup::new().size(1000, 720).motion(false),
        App {
            chat,
            ..Default::default()
        },
    );
    let open = |h: &mut Harness<App>| {
        h.click(Role::Button, "选项");
        h.frame();
        h.click(Role::MenuItem, "全群自动签到")
    };
    open(&mut h);
    h.frame();
    h.frame();
    h.click(Role::Button, "开始签到");
    for receiver in &mut commands {
        while receiver.try_recv().is_ok() {}
    }
    update(&mut h);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendGroupSign { room_id: -7 })
    ));
    // 不让较慢的测试机器在两次界面操作之间碰到真实倒计时。
    let scheduled = Some(Instant::now() + Duration::from_secs(60));
    h.app.chat.auto_sign.next_tick_at = scheduled;
    let request = h.click(Role::Button, "在独立窗口中打开");
    let [(window, options)] = request.open_windows.as_slice() else {
        panic!("应只申请创建一个签到窗口");
    };
    let window = *window;
    assert_eq!(window, super::view::window());
    assert!(options.resizable && options.icon.is_some());
    assert!(
        h.find(Role::Dialog, "全群自动签到").is_some(),
        "建窗确认前保留模态"
    );

    let windows = [Window::MAIN, window];
    h.ctx.set_windows(Window::MAIN, &windows);
    h.frame();
    h.frame();
    h.app.chat.selected = h
        .app
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 2)
        .unwrap();
    h.frame();
    let raise = open(&mut h);
    let [(raised, _)] = raise.open_windows.as_slice() else {
        panic!("菜单重复打开时应只唤起已有窗口");
    };
    assert_eq!(*raised, window);
    assert!(h.find(Role::Dialog, "全群自动签到").is_none());
    update(&mut h);
    assert_eq!(
        h.app.chat.auto_sign.next_tick_at, scheduled,
        "弹出和唤起不会重排期"
    );

    h.ctx.set_windows(window, &windows);
    h.resize(420, 450);
    h.frame();
    assert!(h.find(Role::Label, "1 / 3").is_some());
    assert!(h.find(Role::Label, "10.0 到 10.0 秒").is_some());
    assert!(h.find(Role::Label, "→ 群 -8（-8）").is_some());
    h.click(Role::Button, "立即签下一个");
    update(&mut h);
    let signs: Vec<Vec<i64>> = commands
        .iter_mut()
        .map(|receiver| {
            std::iter::from_fn(|| receiver.try_recv().ok())
                .filter_map(|command| match command {
                    IcaCommand::SendGroupSign { room_id } => Some(room_id),
                    _ => None,
                })
                .collect()
        })
        .collect();
    assert_eq!(
        signs,
        [vec![-8], vec![]],
        "手动推进只对原任务账号发下一群一次"
    );

    assert!(h.key(Key::Escape).close_window);
    assert!(h.app.chat.auto_sign.running);
    assert_eq!(h.app.chat.auto_sign.done(), 2);
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.resize(1000, 720);
    assert!(open(&mut h).open_windows.is_empty());
    h.frame();
    assert!(
        h.find(Role::Dialog, "全群自动签到").is_some(),
        "关窗后从原入口回到模态"
    );
}

fn visible_queue_rows(h: &Harness<App>) -> Vec<String> {
    h.all(Role::Label)
        .into_iter()
        .filter_map(|element| element.name().map(str::to_owned))
        .filter(|name| name.starts_with(['✔', '→', '·']))
        .collect()
}

/// 782 个待签群：对话框使用 CPUI 默认宽度并加高，范围滑块运行中可拖动，清单虚拟绘制并跟随推进。
#[test]
fn dialog_keeps_range_editable_and_virtual_queue_follows_progress() {
    let (mut chat, _commands) = crowded_fixture();
    start(&mut chat).expect("在线状态可以开始");
    assert_eq!(chat.auto_sign.total(), 782);
    chat.auto_sign.open = true;
    chat.auto_sign.opening = true;
    let app = App {
        chat,
        ..Default::default()
    };
    let mut h = Harness::with(Setup::new().size(960, 720).motion(false), app);
    // 任务推进在 App::update 里做；Harness 只画帧，所以先按真实主循环更新一次。
    update(&mut h);
    // 运行中的任务会持续请求重绘，不能用 settle 等空闲；固定推进两帧让对话框展开。
    h.frame();
    h.frame();

    let dialog = h.get(Role::Dialog, "全群自动签到").rect();
    assert!(
        dialog.x >= 0.0 && dialog.x + dialog.w <= 960.0 && dialog.w >= 500.0,
        "对话框应使用 CPUI 默认面板宽度并完整落在窗口内：{dialog:?}"
    );
    assert!(h.find(Role::Label, "2.0 到 3.0 秒").is_some());
    let low = h.get(Role::Slider, "最小值").rect();
    let high = h.get(Role::Slider, "最大值").rect();
    assert_eq!(low, high, "两个端点共用同一条轨道");
    assert!(low.w > 200.0, "范围轨道应有足够拖动宽度：{low:?}");

    // 运行中把轨道右端拖到最大、左端拖到最小：任务不停止，端点值清楚更新且不越界。
    let y = low.y + low.h / 2.0;
    h.click_at((low.x + low.w - 8.0, y));
    assert!(h.find(Role::Label, "2.0 到 10.0 秒").is_some());
    assert!(h.app.chat.auto_sign.running, "调整上限不应停止任务");
    h.click_at((low.x + 8.0, y));
    assert!(h.find(Role::Label, "0.1 到 10.0 秒").is_some());
    assert!(h.app.chat.auto_sign.running, "调整下限不应停止任务");
    assert!(h.find(Role::Button, "停止").is_some());

    let rows = visible_queue_rows(&h);
    assert!(rows.len() >= 6, "待签队列应获得足够高度：{rows:?}");
    assert!(rows.len() < 100, "782 行不应一次全部绘制：{}", rows.len());
    assert!(
        rows.iter().any(|row| row.starts_with("✔ 测试群 1（")),
        "首行应标记已处理：{rows:?}"
    );
    assert!(
        rows.iter().any(|row| row.starts_with("→ 测试群 2（")),
        "第二行应标记为下一个：{rows:?}"
    );
    assert!(!rows.iter().any(|row| row.contains("测试群 782")));

    // 连续推进 30 个群，清单自动滚到新的目标行。
    for _ in 0..30 {
        h.app.chat.auto_sign.next_tick_at = Some(Instant::now());
        update(&mut h);
        h.frame();
    }
    h.frame();
    let rows = visible_queue_rows(&h);
    assert!(
        rows.iter().any(|row| row == "→ 测试群 32（-1032）"),
        "应自动跟随到当前目标：{rows:?}"
    );

    // 用户手动滚开查看后面的群后，空闲帧不会把列表拉回目标。
    let target = h.get(Role::Label, "→ 测试群 32（-1032）");
    h.scroll_at(target.center(), 0.0, 560.0);
    h.frame();
    h.frame();
    let rows = visible_queue_rows(&h);
    assert!(
        !rows.iter().any(|row| row == "→ 测试群 32（-1032）"),
        "手动滚动后不应每帧拉回目标：{rows:?}"
    );

    // 队列推进到下一个群时才再次跟随。
    h.app.chat.auto_sign.next_tick_at = Some(Instant::now());
    update(&mut h);
    h.frame();
    h.frame();
    let rows = visible_queue_rows(&h);
    assert!(
        rows.iter().any(|row| row == "→ 测试群 33（-1033）"),
        "推进后应自动滚到新目标：{rows:?}"
    );

    // 最小窗口：收起次要说明，对话框完整落在窗口里，清单仍留出可滚动区域。
    let (mut small_chat, _small_commands) = crowded_fixture();
    start(&mut small_chat).expect("在线状态可以开始");
    small_chat.auto_sign.open = true;
    small_chat.auto_sign.opening = true;
    let small_app = App {
        chat: small_chat,
        ..Default::default()
    };
    let mut small = Harness::with(Setup::new().size(380, 480).motion(false), small_app);
    update(&mut small);
    small.frame();
    small.frame();
    let panel = small.get(Role::Dialog, "全群自动签到").rect();
    assert!(
        panel.x >= 0.0
            && panel.y >= 0.0
            && panel.x + panel.w <= 380.0
            && panel.y + panel.h <= 480.0,
        "最小窗口下对话框应完整可见：{panel:?}"
    );
    assert!(small.find(Role::Button, "停止").is_some());
    let rows = visible_queue_rows(&small);
    assert!(
        rows.len() >= 2,
        "最小窗口下清单仍应保留可滚动区域：{rows:?}"
    );
}
