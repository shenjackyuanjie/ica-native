use std::time::Duration;

use cpui::{Key, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::App;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Room};
use crate::preferences::{Alerts, Settings, SettingsExt as _, bind_storage};

fn isolated_dir(case: &str) -> std::path::PathBuf {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("topbar-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("ica_native.toml"), "lang = \"zh-CN\"\n").unwrap();
    path
}

fn cleanup(dir: &std::path::Path) {
    let _ = std::fs::remove_dir_all(dir);
}

fn saved(dir: &std::path::Path) -> ica_config::IcaCfg {
    let text = std::fs::read_to_string(dir.join("ica_native.toml")).unwrap();
    toml::from_str(&text).unwrap()
}

fn demo_app(dir: &std::path::Path) -> App {
    let mut app = App::default();
    app.chat.rooms = vec![
        Room {
            id: 1,
            account: 0,
            name: "读书".into(),
            remote_id: -123_456_789,
            group: true,
            priority: 3,
            ..Room::default()
        },
        Room {
            id: 2,
            account: 0,
            name: "好友".into(),
            remote_id: 42,
            priority: 3,
            ..Room::default()
        },
    ];
    app.chat.selected = 0;
    bind_storage(&mut app.chat, Some(dir.to_path_buf()), false);
    app
}

fn pump(chat: &mut Chat) {
    chat.bridge.as_mut().unwrap().poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
}

fn online_chat() -> (Chat, Vec<UnboundedReceiver<IcaCommand>>) {
    let now = chrono::Utc::now().timestamp_millis();
    let (bridge, commands) = crate::bridge::Bridge::simulated(1);
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    ));
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "setAllRooms",
        serde_json::json!([[{
            "roomId": -7,
            "roomName": "示例群",
            "index": 0,
            "unreadCount": 0,
            "priority": 3,
            "utime": now,
            "lastMessage": {},
            "notifyMode": 1
        }]]),
    ));
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.iter().any(|room| room.account == 1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    chat.route_updates();
    (chat, commands)
}

fn ignore_requests(rx: &mut UnboundedReceiver<IcaCommand>) -> Vec<u64> {
    let mut ids = Vec::new();
    while let Ok(command) = rx.try_recv() {
        if let IcaCommand::SocketApiCallTracked {
            event,
            expect_ack: true,
            request_id,
            ..
        } = command
            && event == "getIgnoredChats"
        {
            ids.push(request_id);
        }
    }
    ids
}

fn inject(chat: &mut Chat, name: &str, data: serde_json::Value) {
    chat.bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol("1", name, data));
    pump(chat);
    chat.route_updates();
}

#[test]
fn notification_sync_is_disabled_offline_and_guards_busy_online_sync() {
    let dir = isolated_dir("sync-offline");
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    h.click(Role::Button, "通知设置");
    assert!(
        h.get(Role::MenuItem, "同步 QQ 通知设置").node.is_disabled(),
        "离线演示没有可同步的通知设置"
    );
    let status = h.app.chat.status.clone();
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.settle();
    assert!(h.app.chat.shell.navigation.syncing.is_empty());
    assert_eq!(h.app.chat.status, status);
    cleanup(&dir);

    let now = chrono::Utc::now().timestamp_millis();
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(1);
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "authSucceed",
        serde_json::json!([{"notifyMode":true,"syncNotificationSettings":true}]),
    ));
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    ));
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "setAllRooms",
        serde_json::json!([[{
            "roomId": -7,
            "roomName": "示例群",
            "index": 0,
            "unreadCount": 0,
            "priority": 3,
            "utime": now,
            "lastMessage": {},
            "notifyMode": 1
        }]]),
    ));
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.iter().any(|room| room.account == 1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    chat.route_updates();
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.click(Role::Button, "通知设置");
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.advance(Duration::from_millis(300));
    let sent: Vec<_> = std::iter::from_fn(|| commands[0].try_recv().ok()).collect();
    let sync_requests = sent
        .iter()
        .filter(|command| {
            matches!(
                command,
                IcaCommand::SocketApiCallTracked { event, expect_ack: true, .. }
                    if event == "syncNotificationSettings"
            )
        })
        .count();
    assert_eq!(
        sync_requests, 1,
        "通知设置菜单只发送一次 syncNotificationSettings 请求"
    );
    assert!(h.app.chat.shell.navigation.is_syncing(1));
    assert!(h.app.chat.status.contains("正在同步"));
    h.click(Role::Button, "通知设置");
    assert!(h.find(Role::MenuItem, "同步 QQ 通知设置").is_none());
    let busy = "正在同步 QQ 通知设置…";
    assert!(h.get(Role::MenuItem, busy).node.is_disabled());
    h.click(Role::MenuItem, busy);
    h.advance(Duration::from_millis(300));
    assert!(
        commands[0].try_recv().is_err(),
        "等待回执时不重复发送同步请求"
    );
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(BridgeEvent::from_protocol(
            "1",
            "socketApiResponse",
            serde_json::json!({
                "event": "syncNotificationSettings", "requestId":h.app.chat.shell.navigation.syncing[0].request_id,
                "ack": [{ "ok": true, "syncedGroups": 2 }]
            }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    assert!(!h.app.chat.shell.navigation.is_syncing(1));
    assert!(
        h.app
            .chat
            .status
            .contains("已同步 QQ 通知设置（更新 2 个群聊）")
    );
}

#[test]
fn topbar_notifications_survive_finishing_an_open_preferences_draft() {
    let dir = isolated_dir("notify-popped");
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    h.shortcut(Shortcut::command(','));
    h.settle();
    let pop = h.click(Role::Button, "在独立窗口中打开").open_windows[0].0;
    let both = [Window::MAIN, pop];
    h.ctx.set_windows(Window::MAIN, &both);
    h.settle();
    h.ctx.set_windows(pop, &both);
    h.settle();

    // 独立偏好窗口里先改一项无关偏好，不保存（隐藏聊天图片现在位于「媒体」）。
    h.click(Role::RadioButton, "媒体");
    h.click(Role::Switch, "隐藏聊天图片");
    assert!(!h.app.chat.preferences.hide_images);

    // 回到主窗用顶栏改通知设置，快捷修改立即落盘。
    h.ctx.set_windows(Window::MAIN, &both);
    h.settle();
    h.click(Role::Button, "通知设置");
    h.click(Role::MenuItem, "新消息提醒");
    h.click(Role::MenuItem, "仅私聊");
    h.click(Role::Button, "通知设置");
    h.click(Role::MenuItem, "提醒最低优先级");
    h.click(Role::MenuItem, "5 级");
    h.settle();
    let demo = saved(&dir).cpui.demo.expect("快捷设置立即写回配置");
    assert_eq!(demo.alerts, Alerts::Direct);
    assert_eq!(demo.reading.notify_level, 5);

    // 返回独立偏好窗口点完成：保留快捷通知修改，同时保存无关偏好编辑。
    h.ctx.set_windows(pop, &both);
    h.settle();
    assert!(h.click(Role::Button, "完成").close_window);
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
    let demo = saved(&dir).cpui.demo.expect("完成保存整份草稿");
    assert!(demo.hide_images, "无关的未保存编辑仍然生效");
    assert_eq!(demo.alerts, Alerts::Direct, "顶栏通知范围不被旧草稿覆盖");
    assert_eq!(demo.reading.notify_level, 5, "提醒优先级不被旧草稿覆盖");

    let restarted = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    let loaded = Settings::current(&restarted.app.chat);
    assert_eq!(loaded.alerts, Alerts::Direct);
    assert_eq!(loaded.reading.notify_level, 5);
    assert!(restarted.app.chat.preferences.hide_images);
    cleanup(&dir);
}

#[test]
fn disconnected_account_disables_sync_and_does_not_mark_ignored_list_synced() {
    let dir = isolated_dir("disconnected");
    let now = chrono::Utc::now().timestamp_millis();
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(1);
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    ));
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "setAllRooms",
        serde_json::json!([[{
            "roomId": -7,
            "roomName": "示例群",
            "index": 0,
            "unreadCount": 0,
            "priority": 3,
            "utime": now,
            "lastMessage": {},
            "notifyMode": 1
        }]]),
    ));
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.iter().any(|room| room.account == 1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    chat.route_updates();
    chat.bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol(
            "1",
            "setOffline",
            serde_json::json!([]),
        ));
    pump(&mut chat);
    chat.route_updates();
    assert!(chat.rooms.iter().any(|room| room.account == 1));
    assert!(chat.account_uid(1).is_none(), "断线后账号身份不再就绪");
    while commands[0].try_recv().is_ok() {}
    let status = chat.status.clone();
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );

    h.click(Role::Button, "通知设置");
    assert!(
        h.get(Role::MenuItem, "同步 QQ 通知设置").node.is_disabled(),
        "Bridge 对象仍在但当前账号断线时不能同步"
    );
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.settle();
    assert!(commands[0].try_recv().is_err());
    assert!(h.app.chat.shell.navigation.syncing.is_empty());
    assert_eq!(h.app.chat.status, status);
    h.key(Key::Escape);
    h.settle();

    h.click(Role::Button, "选项");
    h.settle();
    assert!(
        h.get(Role::MenuItem, "同步 QQ 通知设置").node.is_disabled(),
        "选项菜单复用同一账号就绪判断"
    );
    assert!(h.app.chat.shell.navigation.ignored_pending.is_empty());
    assert!(
        h.app.chat.shell.navigation.ignored_synced.is_empty(),
        "断线时请求失败不能把账号标记为已同步忽略名单"
    );
    assert!(
        commands[0].try_recv().is_err(),
        "断线账号打开选项不应派发忽略名单请求"
    );
    cleanup(&dir);
}

#[test]
fn ignored_list_recovers_after_failed_or_interrupted_request_on_reconnect() {
    let dir = isolated_dir("ignored-reconnect");
    let (chat, mut commands) = online_chat();
    while commands[0].try_recv().is_ok() {}
    let first = chat.bridge.as_ref().unwrap().generation(1);
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );

    // 第一代连接：请求发出后异步失败，只记本代拒绝逐帧重发。
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    assert_eq!(ids.len(), 1);
    let first_id = ids[0];
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored_pending
            .iter()
            .any(|entry| entry.account == 1
                && entry.generation == first
                && entry.request_id == first_id)
    );
    h.frame();
    assert!(ignore_requests(&mut commands[0]).is_empty());
    inject(
        &mut h.app.chat,
        "commandFailed",
        serde_json::json!({
            "kind": "socketApiCall",
            "event": "getIgnoredChats",
            "requestId": first_id,
            "message": "超时"
        }),
    );
    assert!(h.app.chat.shell.navigation.ignored_pending.is_empty());
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored_synced
            .contains(&(1, first))
    );
    assert!(h.app.chat.status.contains("忽略名单同步失败"));
    h.frame();
    assert!(
        ignore_requests(&mut commands[0]).is_empty(),
        "失败后菜单保持打开也不重发"
    );
    h.key(Key::Escape);
    h.frame();
    assert!(h.find(Role::MenuItem, "当前账号").is_none());

    // 断线重置后重连：新代际自动获取一次并成功更新名单。
    inject(&mut h.app.chat, "setOffline", serde_json::json!([]));
    assert!(h.app.chat.shell.navigation.ignored_pending.is_empty());
    assert!(h.app.chat.shell.navigation.ignored_synced.is_empty());
    inject(
        &mut h.app.chat,
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    );
    let second = h.app.chat.bridge.as_ref().unwrap().generation(1);
    assert_ne!(second, first);
    ignore_requests(&mut commands[0]);
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    assert_eq!(ids.len(), 1);
    let second_id = ids[0];
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored_pending
            .iter()
            .any(|entry| entry.account == 1
                && entry.generation == second
                && entry.request_id == second_id)
    );
    inject(
        &mut h.app.chat,
        "socketApiResponse",
        serde_json::json!({
            "event": "getIgnoredChats",
            "requestId": second_id,
            "ack": [{ "id": -8, "name": "被忽略" }]
        }),
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored
            .iter()
            .any(|entry| entry.account == 1 && entry.remote == -8)
    );
    assert!(h.app.chat.shell.navigation.ignored_pending.is_empty());
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored_synced
            .contains(&(1, second))
    );
    h.frame();
    assert!(h.find(Role::MenuItem, "恢复 被忽略").is_some());

    // 请求在途断线：重置清掉在途标记，重连后可再次请求且只发一次。
    h.key(Key::Escape);
    h.frame();
    inject(&mut h.app.chat, "setOffline", serde_json::json!([]));
    inject(
        &mut h.app.chat,
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    );
    let third = h.app.chat.bridge.as_ref().unwrap().generation(1);
    assert_ne!(third, second);
    ignore_requests(&mut commands[0]);
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    assert_eq!(ids.len(), 1);
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored_pending
            .iter()
            .any(|entry| entry.account == 1
                && entry.generation == third
                && entry.request_id == ids[0])
    );
    h.key(Key::Escape);
    h.frame();

    inject(&mut h.app.chat, "setOffline", serde_json::json!([]));
    assert!(h.app.chat.shell.navigation.ignored_pending.is_empty());
    assert!(h.app.chat.shell.navigation.ignored_synced.is_empty());
    inject(
        &mut h.app.chat,
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    );
    let fourth = h.app.chat.bridge.as_ref().unwrap().generation(1);
    assert_ne!(fourth, third);
    ignore_requests(&mut commands[0]);
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    assert_eq!(ids.len(), 1);
    let fourth_id = ids[0];
    inject(
        &mut h.app.chat,
        "socketApiResponse",
        serde_json::json!({
            "event": "getIgnoredChats",
            "requestId": fourth_id,
            "ack": [{ "id": -9, "name": "重连后恢复" }]
        }),
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored
            .iter()
            .any(|entry| entry.account == 1 && entry.remote == -9)
    );
    cleanup(&dir);
}

#[test]
fn stale_ignored_replies_cannot_settle_a_newer_generation_request() {
    let dir = isolated_dir("ignored-stale");
    let (chat, mut commands) = online_chat();
    while commands[0].try_recv().is_ok() {}
    let first = chat.bridge.as_ref().unwrap().generation(1);
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    assert_eq!(ids.len(), 1);
    let old_id = ids[0];
    h.key(Key::Escape);
    h.frame();

    // 第一代在途时断线重登并发出第二代请求 B。
    inject(&mut h.app.chat, "setOffline", serde_json::json!([]));
    inject(
        &mut h.app.chat,
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    );
    let second = h.app.chat.bridge.as_ref().unwrap().generation(1);
    assert_ne!(second, first);
    ignore_requests(&mut commands[0]);
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    assert_eq!(ids.len(), 1);
    let new_id = ids[0];
    assert_ne!(new_id, old_id);

    // A 的迟到失败与迟到成功都不能结算 B。
    inject(
        &mut h.app.chat,
        "commandFailed",
        serde_json::json!({
            "kind": "socketApiCall",
            "event": "getIgnoredChats",
            "requestId": old_id,
            "message": "旧请求超时"
        }),
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored_pending
            .iter()
            .any(|entry| entry.account == 1
                && entry.generation == second
                && entry.request_id == new_id)
    );
    inject(
        &mut h.app.chat,
        "socketApiResponse",
        serde_json::json!({
            "event": "getIgnoredChats",
            "requestId": old_id,
            "ack": [{ "id": -66, "name": "旧名单" }]
        }),
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored
            .iter()
            .all(|entry| entry.remote != -66),
        "旧代际成功回执不能写入忽略名单"
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored_pending
            .iter()
            .any(|entry| entry.account == 1
                && entry.generation == second
                && entry.request_id == new_id)
    );

    // B 的真实成功回包仍能正常结算并写入名单。
    inject(
        &mut h.app.chat,
        "socketApiResponse",
        serde_json::json!({
            "event": "getIgnoredChats",
            "requestId": new_id,
            "ack": [{ "id": -77, "name": "新名单" }]
        }),
    );
    assert!(h.app.chat.shell.navigation.ignored_pending.is_empty());
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored
            .iter()
            .any(|entry| entry.account == 1 && entry.remote == -77)
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored_synced
            .contains(&(1, second))
    );
    cleanup(&dir);
}

#[test]
fn all_bad_ignored_rows_keep_local_list_but_valid_empty_array_clears_it() {
    let dir = isolated_dir("ignored-bad-rows");
    let (chat, mut commands) = online_chat();
    while commands[0].try_recv().is_ok() {}
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    let first_id = ids[0];
    inject(
        &mut h.app.chat,
        "socketApiResponse",
        serde_json::json!({
            "event": "getIgnoredChats",
            "requestId": first_id,
            "ack": [{ "id": -8, "name": "原忽略" }]
        }),
    );
    assert_eq!(
        h.app
            .chat
            .shell
            .navigation
            .ignored
            .iter()
            .filter(|entry| entry.account == 1)
            .count(),
        1
    );
    h.key(Key::Escape);
    h.frame();

    // 新代际请求收到非空但全部无效的行数组：视为畸形回包，保留原名单。
    inject(&mut h.app.chat, "setOffline", serde_json::json!([]));
    inject(
        &mut h.app.chat,
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    );
    ignore_requests(&mut commands[0]);
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    let bad_id = ids[0];
    inject(
        &mut h.app.chat,
        "socketApiResponse",
        serde_json::json!({
            "event": "getIgnoredChats",
            "requestId": bad_id,
            "ack": ["boom"]
        }),
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored
            .iter()
            .any(|entry| entry.account == 1 && entry.remote == -8),
        "全坏行数组不能清空已有忽略名单"
    );
    assert!(h.app.chat.status.contains("无法解析"));
    h.key(Key::Escape);
    h.frame();

    // 显式空数组合法，代表权威空名单，可以清空。
    inject(&mut h.app.chat, "setOffline", serde_json::json!([]));
    inject(
        &mut h.app.chat,
        "onlineData",
        serde_json::json!([{"uin": 1001, "online": true}]),
    );
    ignore_requests(&mut commands[0]);
    h.click(Role::Button, "选项");
    h.frame();
    let ids = ignore_requests(&mut commands[0]);
    let empty_id = ids[0];
    inject(
        &mut h.app.chat,
        "socketApiResponse",
        serde_json::json!({
            "event": "getIgnoredChats",
            "requestId": empty_id,
            "ack": []
        }),
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .ignored
            .iter()
            .all(|entry| entry.account != 1),
        "合法空数组应清空该账号忽略名单"
    );
    cleanup(&dir);
}

#[test]
fn own_avatar_opens_or_creates_only_the_current_accounts_self_chat() {
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(2);
    for (account, uid) in [(1, 1001), (2, 1002)] {
        let remote = if account == 1 { 1002 } else { -7 };
        bridge.inject(BridgeEvent::from_protocol(
            account.to_string(),
            "onlineData",
            serde_json::json!([{"uin": uid, "online": true}]),
        ));
        bridge.inject(BridgeEvent::from_protocol(
            account.to_string(),
            "setAllRooms",
            serde_json::json!([[{
                "roomId": remote, "roomName": "普通会话", "index": 0,
                "unreadCount": 0, "priority": 3, "utime": 1, "lastMessage": {}
            }]]),
        ));
    }
    let mut chat = Chat::new(Some(bridge));
    pump(&mut chat);
    chat.route_updates();
    let other_account = chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .unwrap();
    let origin = chat
        .rooms
        .iter()
        .position(|room| room.account == 2)
        .unwrap();
    chat.select(origin);
    chat.preferences.hide_avatars = true;
    for channel in &mut commands {
        while channel.try_recv().is_ok() {}
    }
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    let avatar = "打开自己的私聊";
    let avatar_bounds = h.get(Role::Button, avatar).rect();
    let group_bounds = h.get(Role::Button, "全部").rect();
    assert!(avatar_bounds.y + avatar_bounds.h <= group_bounds.y);
    h.click(Role::Button, avatar);
    assert_eq!(
        (h.app.chat.room().account, h.app.chat.room().remote_id),
        (2, 1002)
    );
    assert!(!h.app.chat.room().group);
    let stable_id = h.app.chat.room().id;
    assert!(
        std::iter::from_fn(|| commands[1].try_recv().ok())
            .any(|cmd| matches!(cmd, IcaCommand::FetchMessages(1002)))
    );
    assert!(
        !std::iter::from_fn(|| commands[0].try_recv().ok())
            .any(|cmd| matches!(cmd, IcaCommand::FetchMessages(1002)))
    );

    h.app.chat.select(other_account);
    h.settle();
    h.click(Role::Button, avatar);
    assert_eq!(
        (h.app.chat.room().account, h.app.chat.room().remote_id),
        (1, 1001)
    );

    h.app.chat.select(origin);
    h.settle();
    h.click(Role::Button, avatar);
    assert_eq!(h.app.chat.room().id, stable_id, "再次打开复用同账号自聊");
    assert_eq!(
        h.app
            .chat
            .rooms
            .iter()
            .filter(|r| r.account == 2 && r.remote_id == 1002)
            .count(),
        1
    );

    // 本人头像的戳一戳入口应沿用私聊路由，不能只打开会话而不发送动作。
    while commands[1].try_recv().is_ok() {}
    h.secondary_click(Role::Button, avatar);
    h.click(Role::MenuItem, "戳一戳");
    let poke_commands: Vec<_> = std::iter::from_fn(|| commands[1].try_recv().ok()).collect();
    assert!(
        poke_commands.iter().any(|cmd| matches!(
            cmd,
            IcaCommand::SendGroupPoke {
                room_id: 1002,
                target_id: 1002
            }
        )),
        "本人头像应向当前账号的私聊发送戳一戳，实际命令：{poke_commands:?}"
    );
}

#[test]
fn topbar_opens_three_independent_qq_tools() {
    let dir = isolated_dir("qq-tool-entries");
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    let mut windows = vec![Window::MAIN];
    for (entry, control) in [
        ("验证请求", "刷新验证消息"),
        ("QQ 收藏", "新建收藏"),
        ("QQ 闪传", "打开闪传"),
    ] {
        h.ctx.set_windows(Window::MAIN, &windows);
        h.settle();
        h.click(Role::Button, "选项");
        let frame = h.click(Role::MenuItem, entry);
        let [(child, options)] = frame.open_windows.as_slice() else {
            panic!("{entry} 应打开一个原生窗口");
        };
        assert_eq!(options.title, entry);
        assert!(!windows.contains(child), "不同工具不应复用窗口");
        windows.push(*child);
        h.ctx.set_windows(*child, &windows);
        h.settle();
        h.get(Role::Button, control);
    }
    cleanup(&dir);
}

#[test]
fn topbar_current_session_opens_room_actions() {
    let dir = isolated_dir("room-actions");
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    assert!(h.find(Role::Label, "读书 (123456789)").is_some());
    assert!(h.find(Role::Label, "离线演示 · 读书 (123456789)").is_none());
    for label in ["最小化", "最大化", "关闭窗口"] {
        assert!(
            h.find(Role::Button, label).is_none(),
            "顶栏不应绘制自绘窗口按钮 {label}"
        );
    }
    h.click(Role::Button, "当前会话操作");
    for item in [
        "在独立窗口打开",
        "搜索聊天记录",
        "群工具",
        "群资料与成员",
        "会话相册",
        "文件传输与自动下载",
        "置顶",
        "消息通知",
        "移除会话",
    ] {
        assert!(
            h.find(Role::MenuItem, item).is_some(),
            "顶栏会话菜单缺少 {item}"
        );
    }
    h.click(Role::MenuItem, "置顶");
    h.frame();
    assert!(h.app.chat.rooms[0].pinned);
    h.click(Role::Button, "当前会话操作");
    assert!(h.find(Role::MenuItem, "取消置顶").is_some());
    cleanup(&dir);
}

#[test]
fn topbar_room_menu_closes_when_the_open_room_changes() {
    let dir = isolated_dir("room-menu-identity");
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    h.click(Role::Button, "当前会话操作");
    assert!(h.find(Role::MenuItem, "置顶").is_some());
    h.app.chat.select(1);
    h.frame();
    assert!(
        h.find(Role::MenuItem, "置顶").is_none(),
        "切房后旧会话菜单必须关闭"
    );
    assert!(!h.app.chat.rooms[1].pinned);
    cleanup(&dir);
}
