use crate::App;
use crate::ica::IcaCommand;
use crate::model::{Chat, Message, Room};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};

#[test]
fn opening_filtered_result_keeps_its_draft_unsent() {
    let mut app = App::default();
    let room = |id, name: &str, unread| Room {
        id,
        name: name.into(),
        unread,
        ..Room::default()
    };
    app.chat.rooms = vec![
        room(1, "阅读组 A", 0),
        room(2, "散步社", 1),
        room(3, "阅读组 B", 2),
    ];
    app.chat.rooms[2].draft.text = "修改后再发".into();
    let mut h = Harness::with(Setup::new().size(920, 600), app);
    h.click(Role::Button, "未读");
    h.shortcut(Shortcut::command('k'));
    h.type_text("阅读组");
    assert!(h.find(Role::Button, "阅读组 A").is_none());
    assert!(h.find(Role::Button, "散步社").is_none());
    h.key(Key::Enter);
    h.settle();
    let selected = h.app.chat.room();
    assert_eq!(selected.id, 3);
    assert_eq!(selected.draft.text, "修改后再发");
    assert!(selected.messages.is_empty());
}

#[test]
fn room_menu_and_keyboard_respect_the_open_account_and_hidden_rooms() {
    let mut app = App::default();
    let room = |id, account, name: &str| Room {
        id,
        account,
        name: name.into(),
        remote_id: id,
        priority: 3,
        ..Room::default()
    };
    app.chat.rooms = vec![
        room(1, 1, "相册"),
        room(2, 2, "别的账号"),
        room(3, 1, "工作"),
        room(4, 1, "读书"),
    ];
    let mut h = Harness::with(Setup::new().size(930, 680), app);
    h.secondary_click(Role::Button, "工作");
    h.click(Role::MenuItem, "隐藏会话");
    h.settle();
    assert!(h.find(Role::Button, "工作").is_none());
    h.shortcut(Shortcut::new(Key::Tab).ctrl());
    assert_eq!(h.app.chat.room().name, "读书");
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "标为未读");
    h.settle();
    assert_eq!(h.app.chat.room().unread, 1);
    h.shortcut(Shortcut::new(Key::Up).alt());
    assert_eq!(h.app.chat.room().name, "相册");
    h.click(Role::Button, "已隐藏会话");
    h.secondary_click(Role::Button, "工作");
    h.click(Role::MenuItem, "恢复会话");
    h.settle();
    assert!(h.find(Role::Button, "相册").is_some());
    assert!(h.find(Role::Button, "工作").is_some());
    assert!(h.find(Role::Button, "别的账号").is_none());
}

#[test]
fn removal_rechecks_identity_and_draft_after_confirmation() {
    let mut app = App::default();
    app.chat.rooms = vec![
        Room {
            id: 1,
            name: "保留".into(),
            ..Room::default()
        },
        Room {
            id: 2,
            name: "旧会话".into(),
            ..Room::default()
        },
    ];
    let mut h = Harness::with(Setup::new().size(960, 660), app);
    h.secondary_click(Role::Button, "旧会话");
    h.click(Role::MenuItem, "移除会话");
    h.app.chat.rooms.swap(0, 1);
    h.app.chat.selected = 1;
    h.app.chat.rooms[0].draft.text = "恢复中的草稿".into();
    h.click(Role::Button, "确认移除");
    assert_eq!(h.app.chat.rooms.len(), 2);
    assert_eq!(h.app.chat.rooms[0].draft.text, "恢复中的草稿");
    h.app.chat.rooms[0].draft.text.clear();
    h.secondary_click(Role::Button, "旧会话");
    h.click(Role::MenuItem, "移除会话");
    h.click(Role::Button, "确认移除");
    assert_eq!(h.app.chat.rooms.len(), 1);
    assert_eq!(h.app.chat.room().name, "保留");
}

#[test]
fn previews_decode_mention_markup_before_truncating() {
    let text = format!(
        "{}<IcaAt qq=23>@小明&amp;</IcaAt>看 <IcalinguaAt qq=24>%40C</IcalinguaAt>",
        "前".repeat(78)
    );
    let preview = super::preview::excerpt(&text);
    assert_eq!(preview.chars().count(), 80);
    assert!(preview.ends_with("@小"), "{preview}");
    assert!(
        !preview.contains('<') && !preview.contains("IcaAt"),
        "{preview}"
    );
}

#[test]
fn snapshot_previews_decode_group_mentions_before_history_arrives() {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "读书".into(),
        group: true,
        snapshot: Some(Box::new(Message {
            author: "林栀".into(),
            avatar: "林".into(),
            sender_id: 7,
            time: "12:30".into(),
            text: "<IcaAt qq=7>@小明&amp;</IcaAt>见".into(),
            ..Default::default()
        })),
        ..Room::default()
    }];
    let h = Harness::with(Setup::new().size(920, 600), app);
    assert!(h.find(Role::Label, "林栀：@小明&见").is_some());
}

#[test]
fn hidden_messages_keep_the_sender_and_body_out_of_the_list() {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "读书".into(),
        group: true,
        messages: vec![Message {
            author: "林栀".into(),
            avatar: "林".into(),
            sender_id: 7,
            time: "12:30".into(),
            text: "消息已隐藏".into(),
            hidden: true,
            ..Default::default()
        }],
        ..Room::default()
    }];
    let h = Harness::with(Setup::new().size(920, 600), app);
    let labels: Vec<_> = h
        .all(Role::Label)
        .iter()
        .filter_map(|label| label.name().map(str::to_owned))
        .collect();
    assert!(
        labels.iter().any(|label| label == "消息已隐藏"),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|label| label.contains("林栀")),
        "{labels:?}"
    );
}

#[test]
fn offline_single_account_menu_omits_online_status_and_keeps_the_room() {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        account: 0,
        name: "唯一".into(),
        remote_id: 1,
        ..Room::default()
    }];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(920, 600), app);
    h.click(Role::Button, "账号菜单");
    assert!(h.find(Role::MenuItem, "在线状态").is_none());
    assert!(h.find(Role::MenuItem, "隐身").is_none());
    assert_eq!(h.app.chat.room().id, 1);
}

#[test]
fn online_status_is_sent_only_after_the_user_picks_one() {
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(1);
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "onlineData",
        serde_json::json!([{"uin": 1, "online": true}]),
    ));
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        if chat
            .bridge
            .as_ref()
            .is_some_and(|bridge| !bridge.accounts().is_empty())
        {
            break;
        }
        pump(&mut chat);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        chat.bridge
            .as_ref()
            .is_some_and(|bridge| !bridge.accounts().is_empty()),
        "内存会话未就绪"
    );
    chat.rooms = vec![Room {
        id: 1,
        account: 1,
        name: "唯一".into(),
        remote_id: -1,
        ..Room::default()
    }];
    chat.selected = 0;
    let mut h = Harness::with(
        Setup::new().size(920, 600),
        App {
            chat,
            ..Default::default()
        },
    );
    h.click(Role::Button, "账号菜单");
    // 打开菜单不发送，必须先由用户点选状态。
    assert!(commands[0].try_recv().is_err());
    h.click(Role::MenuItem, "在线状态");
    h.click(Role::MenuItem, "隐身");
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SetOnlineStatus(41))
    ));
}

#[test]
fn room_priority_menu_sets_levels_offline_and_keeps_the_quick_mute() {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "读书".into(),
        remote_id: 1,
        priority: 3,
        ..Room::default()
    }];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(920, 620), app);
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "提醒级别");
    h.click(Role::MenuItem, "5 级");
    h.settle();
    assert_eq!(h.app.chat.rooms[0].priority, 5);
    assert!(!h.app.chat.rooms[0].muted);

    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "提醒级别");
    h.click(Role::MenuItem, "1 级");
    h.settle();
    assert_eq!(h.app.chat.rooms[0].priority, 1);
    assert!(h.app.chat.rooms[0].muted);

    // 快捷免打扰仍在 1 级与 3 级之间切换，不覆盖刚选的级别含义。
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "取消免打扰");
    h.settle();
    assert_eq!(h.app.chat.rooms[0].priority, 3);
    assert!(!h.app.chat.rooms[0].muted);
}

#[test]
fn priority_pick_sends_for_the_open_account_and_waits_for_the_bridge() {
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(2);
    for (account, uin) in [(1usize, 1001i64), (2usize, 2002i64)] {
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            account.to_string(),
            "onlineData",
            serde_json::json!([{ "uin": uin, "online": true }]),
        ));
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            account.to_string(),
            "setAllRooms",
            serde_json::json!([[{
                "roomId": -88 - account as i64,
                "roomName": format!("群 {account}"),
                "index": 0,
                "unreadCount": 0,
                "priority": 3,
                "utime": 1000 * account as i64,
                "lastMessage": {}
            }]]),
        ));
    }
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.len() >= 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    chat.route_updates();
    assert_eq!(chat.rooms.len(), 2);
    let mut h = Harness::with(
        Setup::new().size(930, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    let index = h
        .app
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .expect("账号 1 的会话");
    // 只换选中项，不触发历史拉取：本用例只关心菜单派发，不需要 Bridge 回消息。
    h.app.chat.selected = index;
    h.frame();
    while commands[0].try_recv().is_ok() {}
    while commands[1].try_recv().is_ok() {}

    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "提醒级别");
    // 打开菜单和展开子菜单都不派发，只有点选具体级别才发送。
    assert!(commands[0].try_recv().is_err());
    h.click(Role::MenuItem, "4 级");
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SetRoomPriority {
            room_id: -89,
            priority: 4
        })
    ));
    assert!(commands[1].try_recv().is_err());
    // 回包之前不改本地，派发失败的会话保留原级别。
    assert_eq!(h.app.chat.room().priority, 3);

    // 失败提示只落在命令所属账号的会话上。
    h.app.chat.status.clear();
    let failed = |account: &str| {
        crate::ica::BridgeEvent::from_protocol(
            account,
            "commandFailed",
            serde_json::json!([{ "kind": "setRoomPriority", "roomId": -89 }]),
        )
    };
    crate::shell::event(&mut h.app.chat, 2, &failed("2"));
    assert!(h.app.chat.status.is_empty());
    crate::shell::event(&mut h.app.chat, 1, &failed("1"));
    assert!(h.app.chat.status.contains("修改通知级别"));
    assert_eq!(h.app.chat.room().priority, 3);
}

#[test]
fn ignored_list_comes_from_the_bridge_and_bad_replies_keep_the_local_one() {
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(1);
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "onlineData",
        serde_json::json!([{ "uin": 1001, "online": true }]),
    ));
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "setAllRooms",
        serde_json::json!([[{
            "roomId": -7,
            "roomName": "示例群",
            "index": 0,
            "unreadCount": 0,
            "priority": 3,
            "utime": 100,
            "lastMessage": {}
        }]]),
    ));
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.iter().any(|room| room.remote_id == -7) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    chat.route_updates();
    assert!(chat.rooms.iter().any(|room| room.remote_id == -7));
    let mut h = Harness::with(
        Setup::new().size(930, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    while commands[0].try_recv().is_ok() {}
    h.click(Role::Button, "会话管理");
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SocketApiCall { event, expect_ack: true, .. }) if event == "getIgnoredChats"
    ));

    // 回包把权威名单填进来，随后的菜单直接列出可以恢复的会话。
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "socketApiResponse",
            serde_json::json!({
                "event": "getIgnoredChats",
                "ack": [{ "id": -7, "name": "示例群" }, { "id": -8, "name": "别的群" }]
            }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    let ignored = h.app.chat.shell.navigation.ignored.clone();
    assert_eq!(ignored.len(), 2);
    assert!(
        ignored
            .iter()
            .any(|entry| entry.account == 1 && entry.remote == -8 && entry.name == "别的群")
    );
    // 菜单一直开着，回包到达后直接列出可以恢复的会话。
    h.frame();
    assert!(h.find(Role::MenuItem, "恢复 别的群").is_some());
    assert!(commands[0].try_recv().is_err(), "同账号只要过一次名单");

    // 畸形回包与失败回执都不崩：保留已有名单，只留一次可读提示。
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "socketApiResponse",
            serde_json::json!({ "event": "getIgnoredChats", "ack": "boom" }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    assert_eq!(h.app.chat.shell.navigation.ignored.len(), 2);
    assert!(h.app.chat.status.contains("无法解析"));

    h.app.chat.status.clear();
    h.app.chat.bridge.as_mut().unwrap().inject(
        crate::ica::BridgeEvent::from_protocol(
            "1",
            "commandFailed",
            serde_json::json!({ "kind": "socketApiCall", "event": "getIgnoredChats", "message": "超时" }),
        ),
    );
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    assert_eq!(h.app.chat.shell.navigation.ignored.len(), 2);
    assert!(h.app.chat.status.contains("同步失败"));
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
fn notify_mode_writes_four_levels_and_a_list_without_the_field_keeps_the_local_one() {
    // 离线：四档直接落到本地优先级与免打扰，顺序与菜单一致。
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "读书".into(),
        remote_id: -7,
        group: true,
        priority: 3,
        notify_mode: 1,
        ..Room::default()
    }];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(920, 620), app);
    for (label, mode, priority, muted) in [
        ("免打扰", 4, 1, true),
        ("仅提及", 2, 1, true),
        ("屏蔽", 3, 1, true),
        ("全部提醒", 1, 3, false),
    ] {
        h.click(Role::Button, "会话选项");
        h.click(Role::MenuItem, "消息通知");
        h.click(Role::MenuItem, label);
        h.settle();
        let room = &h.app.chat.rooms[0];
        assert_eq!(
            (room.notify_mode, room.priority, room.muted),
            (mode, priority, muted),
            "{label}"
        );
    }

    // 连接态：下发里没有 notifyMode 时不覆盖本机选择，带了就跟随 Bridge。
    let (bridge, _commands) = crate::bridge::Bridge::simulated(1);
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "onlineData",
        serde_json::json!([{ "uin": 1001, "online": true }]),
    ));
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "setAllRooms",
        serde_json::json!([[{
            "roomId": -7,
            "roomName": "示例群",
            "index": 0,
            "unreadCount": 0,
            "priority": 3,
            "utime": 100,
            "lastMessage": {}
        }]]),
    ));
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.iter().any(|room| room.remote_id == -7) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    chat.route_updates();
    let index = chat
        .rooms
        .iter()
        .position(|room| room.remote_id == -7)
        .expect("示例群");
    chat.rooms[index].notify_mode = 3;
    let mut without_mode = serde_json::json!({
        "roomId": -7,
        "roomName": "示例群",
        "index": 0,
        "unreadCount": 0,
        "utime": 100,
        "lastMessage": {},
        "priority": 3,
    });
    chat.bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "updateRoom",
            serde_json::json!([without_mode]),
        ));
    pump(&mut chat);
    chat.route_updates();
    assert_eq!(chat.rooms[index].notify_mode, 3, "缺少字段时保留本机选择");
    without_mode["notifyMode"] = serde_json::json!(1);
    chat.bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "updateRoom",
            serde_json::json!([without_mode]),
        ));
    pump(&mut chat);
    chat.route_updates();
    assert_eq!(
        chat.rooms[index].notify_mode, 1,
        "下发带了 notifyMode 就跟随"
    );
}

#[test]
fn ignoring_a_chat_hides_it_clears_unread_and_can_be_restored_from_management() {
    let mut app = App::default();
    app.chat.rooms = vec![
        Room {
            id: 1,
            name: "同事".into(),
            remote_id: 11,
            unread: 2,
            ..Room::default()
        },
        Room {
            id: 2,
            name: "家人".into(),
            remote_id: 12,
            ..Room::default()
        },
    ];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(920, 620), app);
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "忽略该会话");
    h.settle();
    assert!(h.find(Role::Button, "同事").is_none(), "忽略后从列表消失");
    assert_eq!(h.app.chat.rooms[0].unread, 0, "忽略后不计未读");
    assert_eq!(h.app.chat.shell.navigation.ignored.len(), 1);
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "恢复 同事");
    h.settle();
    assert!(h.find(Role::Button, "同事").is_some(), "可从会话管理恢复");
    assert!(h.app.chat.shell.navigation.ignored.is_empty());
}

#[test]
fn timed_batch_clean_hides_only_rooms_older_than_the_chosen_range() {
    let now = chrono::Utc::now().timestamp_millis();
    let day = 86_400_000;
    let room = |id, name: &str, days: i64, pinned: bool| Room {
        id,
        name: name.into(),
        remote_id: id,
        activity_ms: now - days * day,
        pinned,
        ..Room::default()
    };
    let mut app = App::default();
    app.chat.rooms = vec![
        room(1, "刚聊过", 1, false),
        room(2, "一周前", 8, false),
        room(3, "一月前", 40, false),
        room(4, "置顶老会话", 40, true),
    ];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(920, 620), app);
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "清理 30 天无新消息的会话");
    h.settle();
    assert!(
        h.find(Role::Button, "确认").is_some(),
        "按时间清理仍要二次确认"
    );
    h.click(Role::Button, "确认");
    h.settle();
    let hidden: Vec<bool> = h.app.chat.rooms.iter().map(|r| r.hidden).collect();
    assert_eq!(
        hidden,
        [false, false, true, false],
        "只清理超过 30 天的非置顶会话"
    );

    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "恢复所有隐藏会话");
    h.settle();
    h.click(Role::Button, "确认");
    h.settle();
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "清理 7 天无新消息的会话");
    h.settle();
    h.click(Role::Button, "确认");
    h.settle();
    let hidden: Vec<bool> = h.app.chat.rooms.iter().map(|r| r.hidden).collect();
    assert_eq!(
        hidden,
        [false, true, true, false],
        "7 天范围内 6 天前的会话保留"
    );
}

#[test]
fn quick_shortcuts_restore_by_account_and_protocol_room_id_not_by_index() {
    // 从另一个会话起步：快捷键必须把选中切到存储里那对（账号, 协议房间号），
    // 只认列表下标或账号序号的实现都过不了。
    let mut app = App::default();
    app.chat.rooms = vec![
        Room {
            id: 1,
            name: "甲".into(),
            remote_id: -11,
            ..Room::default()
        },
        Room {
            id: 2,
            name: "乙".into(),
            remote_id: -12,
            ..Room::default()
        },
    ];
    app.chat.selected = 0;
    let key = crate::shell::manage::OFFLINE_KEY.to_owned();
    app.chat.shell.navigation.load_shortcuts(vec![(key, -12)]);
    let mut h = Harness::with(Setup::new().size(920, 620), app);
    assert_eq!(
        (h.app.chat.room().account, h.app.chat.room().remote_id),
        (0, -11)
    );
    h.shortcut(Shortcut::new('1').alt());
    h.settle();
    let room = h.app.chat.room();
    assert_eq!((room.account, room.remote_id), (0, -12));
    // 菜单跟随当前列表：恢复来的快捷会话可以直接移出，移出后又能重新加入。
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "移出快捷会话");
    h.settle();
    h.click(Role::Button, "会话选项");
    assert!(h.find(Role::MenuItem, "加入快捷会话").is_some());
}

#[test]
fn shortcuts_stored_under_another_account_key_never_open_a_same_numbered_room() {
    // 两个账号都有群 -7；旧快捷项属于账号 1，账号 2 还另有一个 -8。
    // 从账号 2 的 -8 起步按 Alt+1，选中的（账号, 房间号）必须一点不动。
    let (bridge, _commands) = crate::bridge::Bridge::simulated(2);
    let listed = |account: usize, rooms: &[i64]| {
        let rows: Vec<serde_json::Value> = rooms
            .iter()
            .map(|&room_id| {
                serde_json::json!({
                    "roomId": room_id,
                    "roomName": format!("群 {account} · {room_id}"),
                    "index": 0,
                    "unreadCount": 0,
                    "priority": 3,
                    "utime": 100,
                    "lastMessage": {}
                })
            })
            .collect();
        crate::ica::BridgeEvent::from_protocol(
            account.to_string(),
            "setAllRooms",
            serde_json::Value::Array(vec![serde_json::Value::Array(rows)]),
        )
    };
    for (account, uin, rooms) in [(1usize, 1001i64, &[-7i64][..]), (2, 2002, &[-7, -8][..])] {
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            account.to_string(),
            "onlineData",
            serde_json::json!([{ "uin": uin, "online": true }]),
        ));
        bridge.inject(listed(account, rooms));
    }
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.len() >= 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    chat.route_updates();
    let start = chat
        .rooms
        .iter()
        .position(|room| room.account == 2 && room.remote_id == -8)
        .expect("账号 2 的群 -8");
    chat.selected = start;
    // 旧快捷项属于账号 1（登录号 1001）。
    chat.shell
        .navigation
        .load_shortcuts(vec![("uin-1001".to_owned(), -7)]);
    let mut h = Harness::with(
        Setup::new().size(930, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.shortcut(Shortcut::new('1').alt());
    // 连接态下界面每帧都要求重绘，按时间推进而不是等静止。
    h.advance(std::time::Duration::from_millis(300));
    let room = h.app.chat.room();
    assert_eq!(
        (room.account, room.remote_id),
        (2, -8),
        "快捷项不能跨账号键命中，也不能落到同号的别的账号会话上"
    );
}

#[test]
fn failed_settings_without_a_room_id_do_not_stay_optimistic() {
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(1);
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "onlineData",
        serde_json::json!([{ "uin": 1001, "online": true }]),
    ));
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "setAllRooms",
        serde_json::json!([[{
            "roomId": -7,
            "roomName": "示例群",
            "index": 0,
            "unreadCount": 0,
            "priority": 3,
            "utime": 100,
            "lastMessage": {}
        }]]),
    ));
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.iter().any(|room| room.remote_id == -7) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    chat.route_updates();
    let index = chat
        .rooms
        .iter()
        .position(|room| room.remote_id == -7)
        .expect("示例群");
    let mut h = Harness::with(
        Setup::new().size(930, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.app.chat.selected = index;
    h.frame();
    while commands[0].try_recv().is_ok() {}

    // 标为未读先乐观置位；失败回包没有 roomId 也要能找回这次操作并退回。
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "标为未读");
    // 连接态下界面每帧都要求重绘，按时间推进而不是等静止。
    h.advance(std::time::Duration::from_millis(300));
    assert_eq!(h.app.chat.rooms[index].unread, 1);
    assert!(h.app.chat.rooms[index].manual_unread);
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SocketApiCall { event, .. }) if event == "updateRoom"
    ));
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "commandFailed",
            serde_json::json!({
                "kind": "socketApiCall",
                "event": "updateRoom",
                "message": "连接超时"
            }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    h.frame();
    assert_eq!(h.app.chat.rooms[index].unread, 0, "失败后退回回执前的未读");
    assert!(!h.app.chat.rooms[index].manual_unread);
    assert!(h.app.chat.status.contains("未读状态未能同步"));
    assert!(!h.app.chat.status.contains("连接超时"), "不回显服务端原文");

    // 通知设置失败：本地本来没有乐观写入，失败后仍保留原设置并提示。
    h.app.chat.status.clear();
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "消息通知");
    h.click(Role::MenuItem, "免打扰");
    h.advance(std::time::Duration::from_millis(300));
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SocketApiCall { event, .. }) if event == "setRoomNotifyMode"
    ));
    let before = (
        h.app.chat.rooms[index].notify_mode,
        h.app.chat.rooms[index].priority,
        h.app.chat.rooms[index].muted,
    );
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "commandFailed",
            serde_json::json!({
                "kind": "socketApiCall",
                "event": "setRoomNotifyMode",
                "message": "连接超时"
            }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    h.frame();
    let after = (
        h.app.chat.rooms[index].notify_mode,
        h.app.chat.rooms[index].priority,
        h.app.chat.rooms[index].muted,
    );
    assert_eq!(after, before);
    assert!(h.app.chat.status.contains("通知设置未能提交"));
}
