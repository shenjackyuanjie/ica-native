use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::bridge::Bridge;
use crate::chat::history::auto_fetch;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Message};

type RoomSpec = (i64, &'static str, i64);

fn event(account: usize, name: &str, data: Value) -> BridgeEvent {
    BridgeEvent::from_protocol(account.to_string(), name, data)
}

fn pump(chat: &mut Chat) {
    let bridge = chat.bridge.as_mut().expect("需要模拟 Bridge");
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    chat.route_updates();
}

fn wait_for(chat: &mut Chat, done: impl Fn(&Chat) -> bool) {
    for _ in 0..400 {
        if done(chat) {
            return;
        }
        pump(chat);
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("等待 Bridge 事件超时");
}

/// 仅用内存模拟连接；(账号, UIN, 每个会话的 (远端号, 名称, 距今活跃毫秒数))。
fn simulated(
    accounts: &[(usize, i64, Vec<RoomSpec>)],
) -> (Chat, Vec<UnboundedReceiver<IcaCommand>>) {
    let now_ms = chrono::Local::now().timestamp_millis();
    let count = accounts
        .iter()
        .map(|(account, _, _)| *account)
        .max()
        .unwrap_or(0);
    let (bridge, mut commands) = Bridge::simulated(count);
    for (account, uin, rooms) in accounts {
        bridge.inject(event(
            *account,
            "onlineData",
            json!([{"uin": uin, "online": true}]),
        ));
        let list: Vec<Value> = rooms
            .iter()
            .enumerate()
            .map(|(index, (remote, name, age_ms))| {
                json!({
                    "roomId": remote,
                    "roomName": name,
                    "index": index,
                    "unreadCount": 0,
                    "priority": 3,
                    "utime": now_ms - age_ms,
                    "lastMessage": {}
                })
            })
            .collect();
        bridge.inject(event(*account, "setAllRooms", json!([list])));
    }
    let mut chat = Chat::new(Some(bridge));
    wait_for(&mut chat, |chat| {
        let bridge = chat.bridge.as_ref().unwrap();
        accounts.iter().all(|(account, _, rooms)| {
            bridge.account_uid(*account).is_some()
                && chat
                    .rooms
                    .iter()
                    .filter(|room| room.account == *account)
                    .count()
                    == rooms.len()
        })
    });
    // 首屏选中会话的自动快照请求不属于这里要验证的启动补拉。
    for room in &mut chat.rooms {
        room.loading = false;
    }
    for rx in &mut commands {
        while rx.try_recv().is_ok() {}
    }
    (chat, commands)
}

#[test]
fn startup_fetch_orders_recent_rooms_per_account_and_advances_once_per_outcome() {
    let day = 24 * 60 * 60 * 1_000;
    let (mut chat, mut commands) = simulated(&[
        (
            1,
            1001,
            vec![
                (100, "较早的私聊", 8 * day),
                (101, "新私聊", 1_000),
                (-201, "新群聊", 2_000),
            ],
        ),
        (2, 2002, vec![(301, "另一账号", 1_000)]),
    ]);
    chat.preferences.reading.fetch_history_on_start = true;
    auto_fetch::tick(&mut chat);
    let first = commands[0].try_recv().expect("账号 1 应发出第一个补拉");
    assert!(matches!(
        first,
        IcaCommand::FetchLatestHistory {
            room_id: 101,
            current_loaded_messages: 0
        }
    ));
    let other = commands[1].try_recv().expect("账号 2 独立补拉");
    assert!(matches!(
        other,
        IcaCommand::FetchLatestHistory { room_id: 301, .. }
    ));
    let notice = auto_fetch::notice(&chat).expect("非静默模式应显示进度");
    assert!(notice.contains("正在获取历史消息"));
    assert!(notice.contains("[1]") && notice.contains("新私聊"));

    // 发消息等其它操作也会广播 closeLoading；上翻分页回执也不是 fetchHistory 的完成回执。
    crate::chat::lookup::on_event(&mut chat, 1001, &event(1, "closeLoading", json!(null)));
    crate::chat::lookup::on_event(
        &mut chat,
        2002,
        &event(
            2,
            "appendOlderMessages",
            json!([{"roomId": 301, "messages": []}]),
        ),
    );
    crate::chat::lookup::on_event(
        &mut chat,
        2002,
        &event(2, "commandFailed", json!({"kind": "sendMessage"})),
    );
    auto_fetch::tick(&mut chat);
    assert!(
        commands[0].try_recv().is_err(),
        "其它 closeLoading 不应让账号 1 续拉下一个"
    );
    assert!(
        commands[1].try_recv().is_err(),
        "账号 2 仍在途，不应被无关回执结算"
    );
    assert!(
        auto_fetch::notice(&chat).is_some_and(|text| text.contains("正在获取历史消息")),
        "无关回执后仍在拉取"
    );

    // 账号 1 的第一页完成后补下一个近期会话；账号 2 仍在途，不重复派发。
    crate::chat::lookup::on_event(
        &mut chat,
        1001,
        &event(1, "setMessages", json!([{"roomId": 101, "messages": []}])),
    );
    auto_fetch::tick(&mut chat);
    let second = commands[0].try_recv().expect("接着拉下一个会话");
    assert!(matches!(
        second,
        IcaCommand::FetchLatestHistory { room_id: -201, .. }
    ));
    assert!(commands[1].try_recv().is_err());

    // 失败只推进当前项，不重试同一会话。
    crate::chat::lookup::on_event(
        &mut chat,
        1001,
        &event(
            1,
            "commandFailed",
            json!({"kind": "fetchHistory", "roomId": -201, "message": "拒绝"}),
        ),
    );
    auto_fetch::tick(&mut chat);
    assert!(commands[0].try_recv().is_err());
    assert!(auto_fetch::notice(&chat).is_some_and(|text| {
        text.contains("[1] 历史消息获取完成") && text.contains("失败 1")
    }));

    // 账号 2 只有收到本会话的 setMessages 才结算完成。
    crate::chat::lookup::on_event(&mut chat, 2002, &event(2, "closeLoading", json!(null)));
    auto_fetch::tick(&mut chat);
    assert!(
        auto_fetch::notice(&chat)
            .is_some_and(|text| { text.contains("[2] 正在获取历史消息") })
    );
    crate::chat::lookup::on_event(
        &mut chat,
        2002,
        &event(2, "setMessages", json!([{"roomId": 301, "messages": []}])),
    );
    auto_fetch::tick(&mut chat);
    assert!(commands[1].try_recv().is_err());
    assert!(auto_fetch::notice(&chat).is_some_and(|text| {
        text.contains("[2] 历史消息获取完成") && text.contains("成功 1")
    }));
}

#[test]
fn late_room_snapshot_is_picked_up_after_login_confirmation() {
    let now_ms = chrono::Local::now().timestamp_millis();
    let (bridge, mut commands) = Bridge::simulated(1);
    bridge.inject(event(
        1,
        "onlineData",
        json!([{"uin": 1001, "online": true}]),
    ));
    let mut chat = Chat::new(Some(bridge));
    wait_for(&mut chat, |chat| {
        chat.bridge.as_ref().unwrap().account_uid(1).is_some()
    });
    chat.preferences.reading.fetch_history_on_start = true;
    auto_fetch::tick(&mut chat);
    assert!(commands[0].try_recv().is_err(), "房间列表未到时不派发");
    // 等再久也不能因为超时就建出空任务；迟到快照仍必须能被接纳。
    super::advance(&mut chat, Instant::now() + Duration::from_secs(30), now_ms);
    auto_fetch::tick(&mut chat);
    assert!(
        !chat.history.auto.accounts.contains_key(&1),
        "没有房间快照时不应建空任务"
    );
    chat.bridge.as_ref().unwrap().inject(event(
        1,
        "setAllRooms",
        json!([[{
            "roomId": 701,
            "roomName": "迟到会话",
            "index": 0,
            "unreadCount": 0,
            "priority": 3,
            "utime": now_ms - 1_000,
            "lastMessage": {}
        }]]),
    ));
    wait_for(&mut chat, |chat| {
        chat.rooms.iter().any(|room| room.remote_id == 701)
    });
    for room in &mut chat.rooms {
        room.loading = false;
    }
    while commands[0].try_recv().is_ok() {}
    auto_fetch::tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv().expect("房间到达后应启动"),
        IcaCommand::FetchLatestHistory { room_id: 701, .. }
    ));
}

#[test]
fn silent_startup_fetch_merges_server_history_without_clearing_or_announcing() {
    let (mut chat, mut commands) = simulated(&[(1, 1001, vec![(401, "静默会话", 1_000)])]);
    let now_ms = chrono::Local::now().timestamp_millis();
    let index = chat
        .rooms
        .iter()
        .position(|room| room.remote_id == 401)
        .expect("会话应已建好");
    chat.rooms[index].messages.push(Message {
        id: 7,
        remote_id: "local-old".into(),
        sender_id: 3,
        author: "乙".into(),
        timestamp_ms: (now_ms / 1_000 - 5) * 1_000,
        time: "12:00".into(),
        text: "已加载的消息".into(),
        ..Default::default()
    });
    chat.preferences.reading.fetch_history_on_start = true;
    chat.preferences.reading.silent_fetch_history = true;
    auto_fetch::tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv().expect("应请求补拉"),
        IcaCommand::FetchLatestHistory {
            room_id: 401,
            current_loaded_messages: 1
        }
    ));
    assert!(auto_fetch::notice(&chat).is_none(), "静默模式不显示进度");
    let unread = chat.rooms[index].unread;
    let wire_time = now_ms / 1_000 - 30;
    chat.bridge.as_ref().unwrap().inject(event(
        1,
        "setMessages",
        json!([{
            "roomId": 401,
            "messages": [{
                "_id": "server-1",
                "username": "甲",
                "senderId": 2,
                "content": "补拉回来的消息",
                "time": wire_time
            }]
        }]),
    ));
    wait_for(&mut chat, |chat| {
        chat.rooms.iter().any(|room| {
            room.remote_id == 401
                && room
                    .messages
                    .iter()
                    .any(|message| message.text == "补拉回来的消息")
        })
    });
    let room = chat
        .rooms
        .iter()
        .find(|room| room.remote_id == 401)
        .unwrap();
    assert!(
        room.messages
            .iter()
            .any(|message| message.text == "已加载的消息"),
        "补拉历史不能清空已有消息"
    );
    assert_eq!(room.messages.len(), 2);
    assert_eq!(room.unread, unread, "补拉历史不按新消息计未读");
    auto_fetch::tick(&mut chat);
    assert!(commands[0].try_recv().is_err());
    assert!(auto_fetch::notice(&chat).is_none());
    assert!(!chat.status.contains("历史消息") && !chat.status.contains("正在获取"));
}

#[test]
fn disconnect_cancels_one_account_and_reconnect_starts_a_fresh_generation() {
    let (mut chat, mut commands) = simulated(&[
        (
            1,
            1001,
            vec![(501, "私聊一", 1_000), (-502, "群聊一", 2_000)],
        ),
        (2, 2002, vec![(601, "账号二", 1_000)]),
    ]);
    chat.preferences.reading.fetch_history_on_start = true;
    auto_fetch::tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv().expect("账号 1 首个任务"),
        IcaCommand::FetchLatestHistory { room_id: 501, .. }
    ));
    assert!(matches!(
        commands[1].try_recv().expect("账号 2 首个任务"),
        IcaCommand::FetchLatestHistory { room_id: 601, .. }
    ));
    let generation = chat.bridge.as_ref().unwrap().generation(1);
    chat.bridge
        .as_ref()
        .unwrap()
        .inject(event(1, "socketDisconnected", json!(null)));
    wait_for(&mut chat, |chat| {
        chat.bridge.as_ref().unwrap().generation(1) != generation
    });
    assert!(!chat.bridge.as_ref().unwrap().accounts().contains(&1));
    assert!(
        !chat.history.auto.accounts.contains_key(&1),
        "断线清空旧代际进度"
    );
    assert!(
        chat.history.auto.accounts.contains_key(&2),
        "其他账号不受影响"
    );
    auto_fetch::tick(&mut chat);
    assert!(commands[0].try_recv().is_err(), "断线后不再续拉");
    assert!(commands[1].try_recv().is_err(), "账号 2 不重复派发");
    crate::chat::lookup::on_event(&mut chat, 2002, &event(2, "closeLoading", json!(null)));
    auto_fetch::tick(&mut chat);
    assert!(
        commands[1].try_recv().is_err() && chat.history.auto.accounts[&2].active.is_some(),
        "closeLoading 不结算账号 2 的在途补拉"
    );
    crate::chat::lookup::on_event(
        &mut chat,
        2002,
        &event(2, "setMessages", json!([{"roomId": 601, "messages": []}])),
    );
    auto_fetch::tick(&mut chat);
    assert!(commands[1].try_recv().is_err());

    // 重连同一账号：新代际重新排队，旧代际的在途响应已无对应状态。
    chat.bridge.as_ref().unwrap().inject(event(
        1,
        "onlineData",
        json!([{"uin": 1001, "online": true}]),
    ));
    wait_for(&mut chat, |chat| {
        chat.bridge.as_ref().unwrap().accounts().contains(&1)
    });
    // 清掉重选会话时可能发出的首屏 FetchMessages。
    while commands[0].try_recv().is_ok() {}
    for room in &mut chat.rooms {
        if room.account == 1 {
            room.loading = false;
        }
    }
    auto_fetch::tick(&mut chat);
    assert!(matches!(
        commands[0].try_recv().expect("重连后应重新开始补拉"),
        IcaCommand::FetchLatestHistory { room_id: 501, .. }
    ));
    let restarted = chat.history.auto.accounts.get(&1).expect("新代际进度");
    assert_eq!(
        restarted.generation,
        chat.bridge.as_ref().unwrap().generation(1)
    );
    assert!(commands[1].try_recv().is_err());
}

#[test]
fn fetch_on_open_controls_select_and_refresh_first_screen_requests() {
    let (mut chat, mut commands) = simulated(&[(
        1,
        1001,
        vec![(801, "甲会话", 1_000), (802, "乙会话", 2_000)],
    )]);
    let first = chat
        .rooms
        .iter()
        .position(|room| room.remote_id == 801)
        .unwrap();
    let second = chat
        .rooms
        .iter()
        .position(|room| room.remote_id == 802)
        .unwrap();
    chat.preferences.reading.fetch_history_on_open = false;
    chat.select(second);
    assert!(
        commands[0].try_recv().is_err(),
        "关闭开关后切换会话不向 Bridge 拉首屏"
    );
    // 保存偏好时把同一个开关同步给 Bridge；就绪/列表刷新也不得绕过它自动拉取。
    chat.bridge.as_mut().unwrap().fetch_history_on_open = false;
    for room in &mut chat.rooms {
        room.loading = false;
    }
    let refreshed = chrono::Local::now().timestamp_millis() + 1_000;
    chat.bridge.as_ref().unwrap().inject(event(
        1,
        "updateRoom",
        json!([{
            "roomId": 802,
            "roomName": "乙会话",
            "index": 0,
            "unreadCount": 0,
            "priority": 3,
            "utime": refreshed,
            "lastMessage": {}
        }]),
    ));
    wait_for(&mut chat, |chat| {
        chat.rooms
            .iter()
            .any(|room| room.remote_id == 802 && room.activity_ms == refreshed)
    });
    assert!(
        commands[0].try_recv().is_err(),
        "刷新选中项时不因旧的自动拉取再请求首屏"
    );

    chat.preferences.reading.fetch_history_on_open = true;
    chat.bridge.as_mut().unwrap().fetch_history_on_open = true;
    for room in &mut chat.rooms {
        room.loading = false;
    }
    chat.select(first);
    assert!(matches!(
        commands[0].try_recv().expect("开启后切会话应拉首屏"),
        IcaCommand::FetchMessages(801)
    ));
}

#[test]
fn disabling_fetch_on_open_still_shows_read_only_local_first_screen() {
    let dir = std::env::temp_dir().join(format!("ica-native-offline-first-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (bridge, _commands) = Bridge::simulated(1);
    let mut app = crate::App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    crate::app::storage::enable_at(&mut app.chat, dir.clone());
    let inject = |app: &mut crate::App, name: &str, data: Value| {
        app.chat
            .bridge
            .as_ref()
            .unwrap()
            .inject(event(1, name, data));
        cpui::doctest::update(|control| cpui::App::update(app, control));
    };
    inject(
        &mut app,
        "onlineData",
        json!([{"uin": 101, "online": true}]),
    );
    inject(
        &mut app,
        "setAllRooms",
        json!([[
            {
                "roomId": 11, "roomName": "一号", "priority": 3, "index": 0,
                "utime": 1_700_000_000_000_i64, "unreadCount": 0, "lastMessage": {}
            },
            {
                "roomId": -22, "roomName": "二号", "priority": 3, "index": 1,
                "utime": 1_700_000_001_000_i64, "unreadCount": 0, "lastMessage": {}
            }
        ]]),
    );
    let posted = |id: &str, text: &str, time: i64| {
        json!({
            "_id": id,
            "username": "甲",
            "senderId": 1001,
            "content": text,
            "time": time,
            "files": []
        })
    };
    inject(
        &mut app,
        "setMessages",
        json!([{"roomId": 11, "messages": [posted("a1", "一号首屏", 1_700_000_000_500_i64)]}]),
    );
    inject(
        &mut app,
        "setMessages",
        json!([{"roomId": -22, "messages": [posted("b1", "二号首屏", 1_700_000_001_500_i64)]}]),
    );
    let path = dir.join("databases").join("101.db");
    let mut chat = crate::app::storage::open_offline(path.to_str().unwrap()).unwrap();
    assert_eq!(chat.rooms.len(), 2);
    let target = chat
        .rooms
        .iter()
        .position(|room| room.messages.is_empty())
        .expect("另一个房间的首屏尚未读取");
    let expected = if chat.rooms[target].remote_id == 11 {
        "一号首屏"
    } else {
        "二号首屏"
    };
    chat.preferences.reading.fetch_history_on_open = false;
    chat.select(target);
    assert!(
        chat.rooms[target]
            .messages
            .iter()
            .any(|message| message.text == expected),
        "关闭自动拉取仍应显示本地离线首屏"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delayed_wakeup_runs_through_the_bridge_runtime() {
    let (bridge, _commands) = Bridge::simulated(1);
    let woke = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&woke);
    let waker = cpui::Waker::new(move || flag.store(true, Ordering::Relaxed));
    bridge.wake_after(Duration::from_millis(20), waker);
    for _ in 0..200 {
        if woke.load(Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(woke.load(Ordering::Relaxed), "超时唤醒应把 update 叫醒");
}

#[test]
fn manual_batch_on_one_account_does_not_block_another_account() {
    let (mut chat, mut commands) = simulated(&[
        (1, 1001, vec![(901, "甲会话", 1_000)]),
        (2, 2002, vec![(902, "乙会话", 1_000)]),
    ]);
    let first = chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .unwrap();
    chat.rooms[first].lookup.batch.running = true;
    chat.preferences.reading.fetch_history_on_start = true;
    auto_fetch::tick(&mut chat);
    assert!(
        commands[0].try_recv().is_err(),
        "本账号正在手动批量拉取时让出，不并发"
    );
    assert!(matches!(
        commands[1].try_recv().expect("其它账号不受阻塞"),
        IcaCommand::FetchLatestHistory { room_id: 902, .. }
    ));
}
