use std::time::Duration;

use cpui::Key;
use cpui::accesskit::Toggled;
use cpui_test::{Harness, Role, Setup};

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
    let mut request = None;
    while let Ok(command) = commands[0].try_recv() {
        request = Some(command);
    }
    assert!(
        matches!(
            request,
            Some(IcaCommand::SocketApiCall { event, expect_ack: true, .. }) if event == "syncNotificationSettings"
        ),
        "通知设置菜单复用 syncNotificationSettings 请求"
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
    assert!(menu.window_menu.is_some(), "右键顶栏空白处弹出系统窗口菜单");
    let opened = h.click(Role::Button, "通知设置");
    assert!(!opened.drag_window, "通知设置按钮优先接收点击，不触发拖动");
    assert!(h.find(Role::MenuItem, "同步 QQ 通知设置").is_some());
    cleanup(&dir);
}
