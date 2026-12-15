use std::time::Duration;

use cpui::accesskit::Toggled;
use cpui::{Key, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::App;
use crate::chat::shell::topbar;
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
fn notification_menu_edits_persist_and_reflect_toggle_state() {
    let dir = isolated_dir("notify");
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    assert!(
        h.find(Role::Label, "离线演示 · 读书 (123456789)").is_some(),
        "顶栏显示当前账号身份和带群号的会话上下文"
    );
    h.click(Role::Button, "通知设置");
    h.click(Role::MenuItem, "新消息提醒");
    h.click(Role::MenuItem, "仅私聊");
    h.settle();
    assert_eq!(Settings::current(&h.app.chat).alerts, Alerts::Direct);

    h.click(Role::Button, "通知设置");
    h.click(Role::MenuItem, "提醒最低优先级");
    h.click(Role::MenuItem, "5 级");
    h.settle();
    assert_eq!(Settings::current(&h.app.chat).reading.notify_level, 5);

    h.click(Role::Button, "通知设置");
    let quiet = "夜间免打扰 · 22:00–08:00";
    h.click(Role::MenuItemCheckBox, quiet);
    h.settle();
    assert!(Settings::current(&h.app.chat).quiet_nights);
    assert_eq!(
        h.get(Role::MenuItemCheckBox, quiet).node.toggled(),
        Some(Toggled::True),
        "菜单保持打开时勾选状态随保存的设置更新"
    );
    h.click(Role::MenuItemCheckBox, "分组统计 @全体");
    h.settle();
    assert!(Settings::current(&h.app.chat).reading.mute_all);
    assert_eq!(
        h.get(Role::MenuItemCheckBox, "分组统计 @全体")
            .node
            .toggled(),
        Some(Toggled::False)
    );
    h.click(Role::MenuItemCheckBox, "消息免打扰");
    h.settle();
    assert!(h.app.chat.rooms[0].muted, "当前会话免打扰沿用会话静音状态");
    assert!(h.app.chat.rooms[0].priority < 3);
    h.key(Key::Escape);
    h.settle();

    let restarted = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    let loaded = Settings::current(&restarted.app.chat);
    assert_eq!(loaded.alerts, Alerts::Direct);
    assert_eq!(loaded.reading.notify_level, 5);
    assert!(loaded.quiet_nights);
    assert!(loaded.reading.mute_all);
    cleanup(&dir);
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
                IcaCommand::SocketApiCall { event, expect_ack: true, .. }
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
                "event": "syncNotificationSettings",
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
fn narrow_topbar_keeps_menus_and_window_controls_reachable() {
    let dir = isolated_dir("narrow");
    let mut h = Harness::with(Setup::new().size(380, 520), demo_app(&dir));
    assert!(
        h.find(Role::Label, "Icalingua").is_none(),
        "窄窗隐藏次要品牌，把宽度留给上下文与入口"
    );
    assert!(h.find(Role::Label, "离线演示 · 读书 (123456789)").is_some());
    let top = topbar::HEIGHT;
    for name in ["通知设置", "选项"] {
        let rect = h.get(Role::Button, name).rect();
        assert!(
            rect.x >= 0.0 && rect.right() <= 380.0 && rect.y >= 0.0 && rect.bottom() <= top,
            "{name} 在窄窗内可见且位于顶栏：{rect:?}"
        );
    }
    if !cfg!(target_os = "macos") {
        for name in ["最小化", "最大化", "关闭窗口"] {
            let rect = h.get(Role::Button, name).rect();
            assert!(
                rect.x >= 0.0 && rect.right() <= 380.0 && rect.y >= 0.0 && rect.bottom() <= top,
                "{name} 在窄窗内可见且位于顶栏：{rect:?}"
            );
        }
        assert!(h.click(Role::Button, "最小化").minimize_window);
        assert_eq!(h.click(Role::Button, "最大化").window_maximized, Some(true));
        assert!(h.click(Role::Button, "关闭窗口").request_close);
    }
    h.click(Role::Button, "通知设置");
    assert!(h.find(Role::MenuItem, "同步 QQ 通知设置").is_some());
    h.key(Key::Escape);
    h.settle();
    h.click(Role::Button, "选项");
    assert!(h.find(Role::MenuItem, "偏好设置").is_some());
    assert!(h.find(Role::MenuItem, "全群自动签到").is_some());
    h.click(Role::MenuItem, "偏好设置");
    h.settle();
    h.get(Role::Button, "完成");
    h.click(Role::Button, "完成");
    h.settle();
    cleanup(&dir);
}

#[test]
fn topbar_drag_double_click_and_window_menu_leave_button_clicks_to_buttons() {
    let dir = isolated_dir("drag");
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    let brand = h.get(Role::Label, "Icalingua").rect();
    assert!(brand.bottom() <= topbar::HEIGHT);
    let (x, y) = (brand.x + 4.0, brand.y + brand.h / 2.0);
    h.press_at((x, y));
    let moved = h.move_to((x + 60.0, y));
    assert!(moved.drag_window, "顶栏空白处拖动应移动窗口");
    h.release_at((x + 60.0, y));
    let double = h.double_click(Role::Label, "Icalingua");
    assert!(
        double.title_bar_double_click,
        "双击顶栏空白处交给系统最大化或还原"
    );
    let menu = h.secondary_click(Role::Label, "Icalingua");
    if cfg!(windows) {
        assert!(
            menu.window_menu.is_some(),
            "Windows 右键顶栏空白处弹出系统窗口菜单"
        );
    }
    let opened = h.click(Role::Button, "通知设置");
    assert!(!opened.drag_window, "通知设置按钮优先接收点击，不触发拖动");
    assert!(h.find(Role::MenuItem, "同步 QQ 通知设置").is_some());
    cleanup(&dir);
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

    // 独立偏好窗口里先改一项无关偏好，不保存。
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
fn minimum_window_at_double_zoom_keeps_topbar_menus_and_window_controls_reachable() {
    let dir = isolated_dir("zoom");
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    h.click(Role::Button, "偏好设置");
    h.settle();
    h.click(Role::RadioButton, "200%");
    h.settle();
    h.click(Role::Button, "完成");
    h.settle();
    assert_eq!(h.ctx.zoom(), 2.0);
    h.resize(380, 480);
    h.settle();
    let view_width = 380.0 / h.ctx.zoom();

    let mut names = vec!["更多"];
    if !cfg!(target_os = "macos") {
        names.extend(["最小化", "最大化", "关闭窗口"]);
    }
    for name in names {
        let rect = h.get(Role::Button, name).rect();
        assert!(
            rect.x >= 0.0
                && rect.right() <= view_width + 0.5
                && rect.y >= 0.0
                && rect.bottom() <= topbar::HEIGHT,
            "{name} 在 200% 缩放的最小窗口内仍可点：{rect:?}，有效宽度 {view_width}"
        );
    }

    h.click(Role::Button, "更多");
    h.settle();
    h.click(Role::MenuItem, "通知设置");
    h.settle();
    assert!(h.get(Role::MenuItem, "同步 QQ 通知设置").node.is_disabled());
    drop(h);

    // 另起一份加载已保存 200% 缩放的应用，验证同一紧凑入口里的选项子菜单。
    let mut h = Harness::with(Setup::new().size(1000, 680), demo_app(&dir));
    h.settle();
    assert_eq!(h.ctx.zoom(), 2.0);
    h.resize(380, 480);
    h.settle();
    h.click(Role::Button, "更多");
    h.settle();
    h.click(Role::MenuItem, "选项");
    h.settle();
    assert!(h.find(Role::MenuItem, "偏好设置").is_some());
    cleanup(&dir);
}
