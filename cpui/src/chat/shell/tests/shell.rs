use crate::App;
use crate::ica::IcaCommand;
use crate::model::{Chat, Message, Room};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};

#[test]
fn dragging_the_chat_list_divider_resizes_without_switching_rooms() {
    let mut h = Harness::with(Setup::new().size(960, 640), App::default());
    let room = h.app.chat.room().name.clone();
    let before = h.get(Role::Button, &room).rect().w;
    let (x, y) = h.only(Role::Splitter).center();
    h.drag_at((x, y), (x + 80.0, y));
    h.settle();
    let after = h.get(Role::Button, &room).rect().w;
    assert!(
        (after - before - 80.0).abs() <= 2.0,
        "拖动分隔条应同步调整会话列表宽度：{before} → {after}"
    );
    assert_eq!(h.app.chat.room().name, room);

    // 窗口变窄时显示宽度临时收口；只点击分隔条不应把较小的显示宽度写成新的保存值。
    h.app.chat.shell.list_width = Some(520.0);
    h.resize(720, 640);
    h.frame();
    let (x, y) = h.only(Role::Splitter).center();
    h.click_at((x, y));
    h.settle();
    assert_eq!(h.app.chat.shell.list_width, Some(520.0));
}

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
fn unread_badges_keep_three_digits_and_cap_above_999() {
    assert_eq!(super::sidebar::badge_label(100), "100");
    assert_eq!(super::sidebar::badge_label(999), "999");
    assert_eq!(super::sidebar::badge_label(1000), "999+");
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
    crate::chat::shell::event(&mut h.app.chat, 2, &failed("2"));
    assert!(h.app.chat.status.is_empty());
    crate::chat::shell::event(&mut h.app.chat, 1, &failed("1"));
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
    let request_id = match commands[0].try_recv() {
        Ok(IcaCommand::SocketApiCallTracked {
            event,
            expect_ack: true,
            request_id,
            ..
        }) if event == "getIgnoredChats" => request_id,
        other => panic!("expected tracked getIgnoredChats, got {other:?}"),
    };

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
                "requestId": request_id,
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

    // 已结算后的旧关联号畸形回包与失败回执都不改状态、不崩，也不清空已有名单。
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
                "requestId": request_id,
                "ack": "boom"
            }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    assert_eq!(h.app.chat.shell.navigation.ignored.len(), 2);

    h.app.chat.status.clear();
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
                "event": "getIgnoredChats",
                "requestId": request_id,
                "message": "超时"
            }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    assert_eq!(h.app.chat.shell.navigation.ignored.len(), 2);
    assert!(!h.app.chat.status.contains("忽略名单同步失败"));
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

fn names(chat: &crate::model::Chat) -> Vec<&str> {
    chat.rooms.iter().map(|room| room.name.as_str()).collect()
}

#[test]
fn batch_cleanup_removes_rooms_instead_of_only_hiding() {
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
    let mut old = room(3, "一月前", 40, false);
    old.draft.text = "没写完".into();
    let mut recent = room(2, "一周前", 8, false);
    recent.unread = 2;
    let mut app = App::default();
    app.chat.rooms = vec![
        room(1, "刚聊过", 1, false),
        recent,
        old,
        room(4, "置顶老会话", 40, true),
    ];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(920, 620), app);
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "清理 30 天无新消息的会话");
    h.settle();
    assert!(
        h.find(Role::Button, "确认").is_some(),
        "永久清理仍要二次确认"
    );
    h.click(Role::Button, "确认");
    h.settle();
    assert_eq!(
        names(&h.app.chat),
        ["刚聊过", "一周前", "置顶老会话"],
        "清理是真正移除会话，不是仅在本机隐藏；旧会话的草稿也随会话一起清掉"
    );
    assert!(h.app.chat.rooms.iter().all(|room| !room.hidden));

    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "清理 7 天无新消息的会话");
    h.settle();
    h.click(Role::Button, "确认");
    h.settle();
    assert_eq!(names(&h.app.chat), ["刚聊过", "置顶老会话"]);

    // 置顶策略：所有未置顶会话都被清理，置顶会话保留。
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "清理所有未置顶会话");
    h.settle();
    h.click(Role::Button, "确认");
    h.settle();
    assert_eq!(names(&h.app.chat), ["置顶老会话"]);

    // 手动隐藏仍走本机恢复入口，不会被批量清理的移除语义吞掉。
    h.secondary_click(Role::Button, "置顶老会话");
    h.click(Role::MenuItem, "隐藏会话");
    h.settle();
    assert!(h.app.chat.rooms[0].hidden);
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "恢复所有隐藏会话");
    h.settle();
    h.click(Role::Button, "确认");
    h.settle();
    assert!(!h.app.chat.rooms[0].hidden);
    assert!(h.find(Role::Button, "置顶老会话").is_some());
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
    let key = crate::chat::shell::manage::OFFLINE_KEY.to_owned();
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
fn restored_quick_shortcut_loads_before_room_menu_and_removes_from_disk() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("shortcut-load-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let key = "demo";
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "甲".into(),
        remote_id: -7,
        group: true,
        ..Room::default()
    }];
    app.chat.selected = 0;
    app.chat
        .groups
        .bind_shortcuts_for_test(0, key, &dir, &[(key.to_owned(), -7)]);
    let mut h = Harness::with(Setup::new().size(920, 620), app);
    assert!(
        h.app.chat.shell.navigation.quick(key, -7),
        "进入聊天界面即已加载已保存的快捷会话"
    );
    // 不先展开会话管理，直接右键会话也要显示真实状态，不能把“移出”错写成“加入”。
    h.secondary_click(Role::Button, "甲");
    assert!(h.find(Role::MenuItem, "移出快捷会话").is_some());
    assert!(h.find(Role::MenuItem, "加入快捷会话").is_none());
    h.click(Role::MenuItem, "移出快捷会话");
    h.settle();
    assert!(!h.app.chat.shell.navigation.quick(key, -7));
    let stored: Vec<(String, i64)> = serde_json::from_slice(
        &std::fs::read(dir.join("shortcuts.json")).expect("移出应写回快捷会话文件"),
    )
    .unwrap();
    assert!(stored.is_empty());
    h.secondary_click(Role::Button, "甲");
    assert!(h.find(Role::MenuItem, "加入快捷会话").is_some());
    let _ = std::fs::remove_dir_all(&dir);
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

fn bridge_room(remote: i64, name: &str, utime: i64, notify: Option<u8>) -> serde_json::Value {
    let mut room = serde_json::json!({
        "roomId": remote,
        "roomName": name,
        "index": 0,
        "unreadCount": 0,
        "priority": 3,
        "utime": utime,
        "lastMessage": {}
    });
    if let Some(mode) = notify {
        room["notifyMode"] = serde_json::json!(mode);
    }
    room
}

fn connected_chat(
    bridge: crate::bridge::Bridge,
    accounts: &[(usize, Vec<serde_json::Value>)],
) -> Chat {
    let expected: usize = accounts.iter().map(|(_, rooms)| rooms.len()).sum();
    for (account, _) in accounts {
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            account.to_string(),
            "onlineData",
            serde_json::json!([{ "uin": *account as i64 + 1000, "online": true }]),
        ));
    }
    for (account, rooms) in accounts {
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            account.to_string(),
            "setAllRooms",
            serde_json::json!([rooms]),
        ));
    }
    let mut chat = Chat::new(Some(bridge));
    for _ in 0..200 {
        pump(&mut chat);
        if chat.rooms.iter().filter(|room| room.account != 0).count() >= expected {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    chat.route_updates();
    chat
}

#[test]
fn connected_batch_cleanup_persists_removal_and_rolls_back_failed_or_stale_targets() {
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(2);
    let now = chrono::Utc::now().timestamp_millis();
    let day = 86_400_000;
    let chat = connected_chat(
        bridge,
        &[
            (
                1,
                vec![
                    bridge_room(-7, "近期", now, None),
                    bridge_room(-8, "旧群A", now - 40 * day, None),
                    bridge_room(-9, "旧群B", now - 40 * day, None),
                    bridge_room(-10, "旧群C", now - 40 * day, None),
                ],
            ),
            (2, vec![bridge_room(-8, "二号旧群", now - 40 * day, None)]),
        ],
    );
    let selected = chat
        .rooms
        .iter()
        .position(|room| room.account == 1 && room.remote_id == -7)
        .expect("账号 1 的近期会话");
    let mut h = Harness::with(
        Setup::new().size(930, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.app.chat.selected = selected;
    h.frame();
    while commands[0].try_recv().is_ok() {}
    while commands[1].try_recv().is_ok() {}
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "清理 30 天无新消息的会话");
    h.advance(std::time::Duration::from_millis(500));
    h.click(Role::Button, "确认");
    h.advance(std::time::Duration::from_millis(1200));
    let mut removed = Vec::new();
    while let Ok(command) = commands[0].try_recv() {
        if let IcaCommand::RemoveChat(remote) = command {
            removed.push(remote);
        }
    }
    removed.sort_unstable();
    assert_eq!(
        removed,
        [-10, -9, -8],
        "清理走 Bridge 的 removeChat 持久移除"
    );
    assert!(commands[1].try_recv().is_err(), "只提交当前账号的清理");
    assert_eq!(h.app.chat.shell.navigation.removals.len(), 3);
    let wake = super::manage::next_wake(&h.app.chat).expect("等待移除时有截止唤醒");
    assert!(
        wake <= super::manage::REMOVAL_TIMEOUT,
        "按清理超时安排下一帧"
    );
    assert!(
        h.app
            .chat
            .shell
            .navigation
            .removals
            .iter()
            .all(|entry| entry.account == 1)
    );
    let second = h
        .app
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 2 && room.remote_id == -8)
        .expect("账号 2 同号会话");
    assert!(
        !h.app
            .chat
            .shell
            .navigation
            .removing(&h.app.chat.rooms[second]),
        "清理等待不能隐藏另一个账号的同号会话"
    );
    // 多账号在线时会话名不带内部账号序号前缀。
    assert!(
        h.find(Role::Button, "旧群A").is_none(),
        "确认后先从列表摘下"
    );
    assert!(h.find(Role::Button, "近期").is_some());

    // 另一个账号的失败回执不命中本账号的等待。
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "2",
            "commandFailed",
            serde_json::json!({ "kind": "removeChat", "roomId": -8, "message": "x" }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    assert_eq!(h.app.chat.shell.navigation.removals.len(), 3);

    // 本账号失败回执：撤销等待记录，会话恢复显示。
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "commandFailed",
            serde_json::json!({ "kind": "removeChat", "roomId": -8, "message": "x" }),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    assert_eq!(h.app.chat.shell.navigation.removals.len(), 2);
    assert!(h.app.chat.status.contains("已恢复显示"));
    h.frame();
    assert!(h.find(Role::Button, "旧群A").is_some(), "失败后恢复显示");
    assert!(h.find(Role::Button, "旧群B").is_none());

    // 成功的移除由 Bridge 的权威会话快照确认：-9 从列表消失，等待记录一并清掉。
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "setAllRooms",
            serde_json::json!([[
                bridge_room(-7, "近期", now, None),
                bridge_room(-8, "旧群A", now - 40 * day, None),
                bridge_room(-10, "旧群C", now - 40 * day, None),
            ]]),
        ));
    pump(&mut h.app.chat);
    h.app.chat.route_updates();
    h.frame();
    assert!(
        !h.app
            .chat
            .rooms
            .iter()
            .any(|room| room.account == 1 && room.remote_id == -9),
        "Bridge 快照里移除的会话不再回来，重连也不会恢复"
    );
    assert_eq!(h.app.chat.shell.navigation.removals.len(), 1);
    assert_eq!(h.app.chat.shell.navigation.removals[0].remote, -10);

    // 连接换代：旧连接的 removeChat 未获确认，不能继续藏会话。
    h.app
        .chat
        .bridge
        .as_mut()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "socketDisconnected",
            serde_json::Value::Null,
        ));
    pump(&mut h.app.chat);
    h.frame();
    assert!(h.app.chat.shell.navigation.removals.is_empty());
    assert!(
        h.app
            .chat
            .rooms
            .iter()
            .any(|room| room.account == 1 && room.remote_id == -10),
        "未确认的会话仍在本地，换代后恢复显示"
    );
    assert!(h.app.chat.status.contains("连接已更新"));
    assert!(h.find(Role::Button, "旧群C").is_some());
    assert!(
        super::manage::next_wake(&h.app.chat).is_none(),
        "等待清零后不再定时唤醒"
    );
}

#[test]
fn notification_sync_matches_receipts_by_account_and_rolls_back_on_failure() {
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(2);
    let now = chrono::Utc::now().timestamp_millis();
    let chat = connected_chat(
        bridge,
        &[
            (1, vec![bridge_room(-7, "示例群", now, Some(1))]),
            (2, vec![bridge_room(-8, "二号群", now, Some(1))]),
        ],
    );
    let selected = chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .expect("账号 1 会话");
    let mut h = Harness::with(
        Setup::new().size(930, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.app.chat.selected = selected;
    h.frame();
    while commands[0].try_recv().is_ok() {}
    let inject = |h: &mut Harness<App>, account: &str, name: &str, data: serde_json::Value| {
        h.app
            .chat
            .bridge
            .as_mut()
            .unwrap()
            .inject(crate::ica::BridgeEvent::from_protocol(account, name, data));
        pump(&mut h.app.chat);
        h.app.chat.route_updates();
    };
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.advance(std::time::Duration::from_millis(300));
    let mut sync_request = None;
    while let Ok(command) = commands[0].try_recv() {
        sync_request = Some(command);
    }
    assert!(
        matches!(
            sync_request,
            Some(IcaCommand::SocketApiCall { event, expect_ack: true, .. }) if event == "syncNotificationSettings"
        ),
        "通过 Bridge 的 syncNotificationSettings 事件并等待 ACK"
    );
    assert!(h.app.chat.shell.navigation.is_syncing(1));
    assert!(
        super::manage::next_wake(&h.app.chat).is_some(),
        "同步等待也安排截止唤醒"
    );
    assert!(h.app.chat.status.contains("正在同步"));
    let index = selected;
    let before = (
        h.app.chat.rooms[index].notify_mode,
        h.app.chat.rooms[index].priority,
        h.app.chat.rooms[index].muted,
    );

    // 同步途中 Bridge 先推送了一条设置变化；失败回执要把它退回去。
    let mut changed = bridge_room(-7, "示例群", now, Some(4));
    changed["priority"] = serde_json::json!(1);
    inject(&mut h, "1", "updateRoom", serde_json::json!([changed]));
    assert_eq!(h.app.chat.rooms[index].notify_mode, 4, "途中更新先落地");

    // 别的账号的回包不命中账号 1 的等待。
    inject(
        &mut h,
        "2",
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings",
            "ack": [{ "ok": true, "syncedGroups": 9 }]
        }),
    );
    assert!(h.app.chat.shell.navigation.is_syncing(1));
    assert!(!h.app.chat.status.contains("已同步"));

    // 失败回执：回滚快照并给出可读原因，不显示原始报错。
    inject(
        &mut h,
        "1",
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings",
            "ack": [{ "ok": false, "syncedGroups": 0, "error": "当前协议适配器不支持同步 QQ 通知设置" }]
        }),
    );
    assert!(!h.app.chat.shell.navigation.is_syncing(1));
    let restored = (
        h.app.chat.rooms[index].notify_mode,
        h.app.chat.rooms[index].priority,
        h.app.chat.rooms[index].muted,
    );
    assert_eq!(restored, before, "失败后恢复同步前的通知设置");
    assert!(h.app.chat.status.contains("同步 QQ 通知设置失败"));
    assert!(h.app.chat.status.contains("不支持"));

    // 成功回执：保留途中落地的变化并报告更新了多少群。
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.advance(std::time::Duration::from_millis(300));
    while commands[0].try_recv().is_ok() {}
    let mut changed = bridge_room(-7, "示例群", now, Some(2));
    changed["priority"] = serde_json::json!(1);
    inject(&mut h, "1", "updateRoom", serde_json::json!([changed]));
    inject(
        &mut h,
        "1",
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings",
            "ack": [{ "ok": true, "syncedGroups": 3 }]
        }),
    );
    assert!(!h.app.chat.shell.navigation.is_syncing(1));
    assert_eq!(h.app.chat.rooms[index].notify_mode, 2, "成功不回滚");
    assert!(
        h.app
            .chat
            .status
            .contains("已同步 QQ 通知设置（更新 3 个群聊）")
    );

    // 命令失败（含 ACK 超时）：同样回滚并清掉等待，迟到回包不再生效。
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.advance(std::time::Duration::from_millis(300));
    let mut changed = bridge_room(-7, "示例群", now, Some(4));
    changed["priority"] = serde_json::json!(1);
    inject(&mut h, "1", "updateRoom", serde_json::json!([changed]));
    inject(
        &mut h,
        "1",
        "commandFailed",
        serde_json::json!({ "kind": "socketApiCall", "event": "syncNotificationSettings", "message": "ACK 等待超时" }),
    );
    assert!(!h.app.chat.shell.navigation.is_syncing(1));
    assert_eq!(h.app.chat.rooms[index].notify_mode, 2, "超时后回滚到同步前");
    assert!(h.app.chat.status.contains("同步 QQ 通知设置失败"));
    assert!(h.app.chat.status.contains("等待回执超时"));
    let status = h.app.chat.status.clone();
    inject(
        &mut h,
        "1",
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings",
            "ack": [{ "ok": true, "syncedGroups": 99 }]
        }),
    );
    assert_eq!(h.app.chat.status, status, "没有等待时的迟到回包被忽略");
}

#[test]
fn notification_sync_failure_keeps_concurrent_edits_and_new_connection_settings() {
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(1);
    let now = chrono::Utc::now().timestamp_millis();
    let chat = connected_chat(
        bridge,
        &[(1, vec![bridge_room(-7, "示例群", now, Some(1))])],
    );
    let mut h = Harness::with(
        Setup::new().size(930, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.frame();
    while commands[0].try_recv().is_ok() {}
    let inject = |h: &mut Harness<App>, name: &str, data: serde_json::Value| {
        h.app
            .chat
            .bridge
            .as_mut()
            .unwrap()
            .inject(crate::ica::BridgeEvent::from_protocol("1", name, data));
        pump(&mut h.app.chat);
        h.app.chat.route_updates();
    };

    // 同步等待中，用户自己把会话改成免打扰；Bridge 随后回推了这个选择。
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.advance(std::time::Duration::from_millis(300));
    while commands[0].try_recv().is_ok() {}
    assert!(h.app.chat.shell.navigation.is_syncing(1));
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "消息通知");
    h.click(Role::MenuItem, "免打扰");
    h.advance(std::time::Duration::from_millis(300));
    let mut requested = false;
    while let Ok(command) = commands[0].try_recv() {
        if matches!(
            command,
            IcaCommand::SocketApiCall { event, .. } if event == "setRoomNotifyMode"
        ) {
            requested = true;
        }
    }
    assert!(requested, "用户修改仍然提交给 Bridge");
    let mut changed = bridge_room(-7, "示例群", now, Some(4));
    changed["priority"] = serde_json::json!(1);
    inject(&mut h, "updateRoom", serde_json::json!([changed]));
    assert_eq!(h.app.chat.rooms[0].notify_mode, 4);

    // 失败的同步回执只能回滚仍与快照一致的会话，不能覆盖用户刚才的修改。
    inject(
        &mut h,
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings",
            "ack": [{ "ok": false, "syncedGroups": 0, "error": "拉取失败" }]
        }),
    );
    assert!(!h.app.chat.shell.navigation.is_syncing(1));
    assert_eq!(
        (
            h.app.chat.rooms[0].notify_mode,
            h.app.chat.rooms[0].priority,
            h.app.chat.rooms[0].muted
        ),
        (4, 1, true),
        "并发修改保留下来"
    );
    assert!(h.app.chat.status.contains("已保留同步后的设置修改"));

    // 换连接后旧同步快照作废：新连接下发的配置不能被旧快照覆盖。
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.advance(std::time::Duration::from_millis(300));
    while commands[0].try_recv().is_ok() {}
    assert!(h.app.chat.shell.navigation.is_syncing(1));
    inject(&mut h, "socketDisconnected", serde_json::Value::Null);
    inject(
        &mut h,
        "onlineData",
        serde_json::json!([{ "uin": 1001, "online": true }]),
    );
    let mut fresh = bridge_room(-7, "示例群", now + 1, Some(2));
    fresh["priority"] = serde_json::json!(1);
    inject(&mut h, "setAllRooms", serde_json::json!([[fresh]]));
    h.frame();
    assert!(!h.app.chat.shell.navigation.is_syncing(1));
    assert_eq!(
        h.app.chat.rooms[0].notify_mode, 2,
        "新连接的通知配置不被旧连接快照回滚"
    );
    assert!(h.app.chat.status.contains("连接已更新"));
    assert!(!h.app.chat.status.contains("已恢复原设置"));
}

#[test]
fn group_assistant_folds_mention_only_groups_and_restores_after_ignore() {
    let mut app = App::default();
    app.chat.rooms = vec![
        Room {
            id: 1,
            remote_id: -7,
            name: "普通群".into(),
            group: true,
            notify_mode: 1,
            priority: 3,
            ..Room::default()
        },
        Room {
            id: 2,
            remote_id: -8,
            name: "通知群".into(),
            group: true,
            notify_mode: 2,
            priority: 1,
            unread: 7,
            ..Room::default()
        },
        Room {
            id: 3,
            remote_id: -9,
            name: "提及群".into(),
            group: true,
            notify_mode: 2,
            priority: 1,
            unread: 2,
            at_me: true,
            ..Room::default()
        },
        Room {
            id: 4,
            remote_id: 5,
            name: "亲友".into(),
            notify_mode: 2,
            priority: 3,
            ..Room::default()
        },
        Room {
            id: 5,
            remote_id: -10,
            name: "屏蔽群".into(),
            group: true,
            notify_mode: 3,
            priority: 1,
            unread: 5,
            at_me: true,
            ..Room::default()
        },
    ];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(930, 680), app);
    assert!(h.find(Role::Button, "普通群").is_some());
    assert!(
        h.find(Role::Button, "亲友").is_some(),
        "私聊即使 notifyMode=2 也不进群助手"
    );
    assert!(
        h.find(Role::Label, "5").is_none(),
        "屏蔽会话即使有未读提及也不浮出计数"
    );
    assert!(h.find(Role::Button, "通知群").is_none(), "默认折叠");
    assert!(h.find(Role::Button, "提及群").is_none());
    h.click(Role::Button, "群助手 · 2");
    h.settle();
    assert!(h.find(Role::Button, "通知群").is_some());
    assert!(h.find(Role::Button, "提及群").is_some());
    assert!(
        h.find(Role::Label, "7").is_none(),
        "群助手的普通未读不浮出计数"
    );
    assert!(h.find(Role::Label, "2").is_some(), "提及未读仍显示计数");

    // 与忽略会话衔接：忽略后从群助手消失、计数减少；恢复后回到群助手且保持展开。
    h.secondary_click(Role::Button, "提及群");
    h.click(Role::MenuItem, "忽略该会话");
    h.settle();
    assert!(h.find(Role::Button, "提及群").is_none());
    assert!(h.find(Role::Button, "群助手 · 1").is_some());
    assert!(h.find(Role::Button, "通知群").is_some(), "展开状态保持");
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "恢复 提及群");
    h.settle();
    assert!(h.find(Role::Button, "群助手 · 2").is_some());
    assert!(h.find(Role::Button, "提及群").is_some());
}

#[test]
fn notify_modes_share_one_unread_and_mention_rule() {
    use crate::preferences::Reading;

    let reading = Reading {
        notify_level: 1,
        ..Reading::default()
    };
    // 与真实 Bridge 下发一致：仅提及映射为 priority=1、muted=true。
    let mut assistant = Room {
        group: true,
        notify_mode: 2,
        priority: 1,
        muted: true,
        unread: 3,
        ..Room::default()
    };
    assert!(!super::assistant::counts_unread(&assistant, reading));
    assistant.at_all = true;
    assert!(
        super::assistant::counts_unread(&assistant, reading),
        "仅提及的 @全体 在允许统计时计数"
    );
    let quiet_all = Reading {
        mute_all: true,
        ..reading
    };
    assert!(
        !super::assistant::counts_unread(&assistant, quiet_all),
        "禁用 @全体 后仅提及的 @全体 不计数"
    );
    assistant.at_me = true;
    assert!(super::assistant::counts_unread(&assistant, reading));
    assert!(super::assistant::counts_unread(&assistant, quiet_all));
    let blocked = Room {
        group: true,
        notify_mode: 3,
        priority: 5,
        unread: 3,
        at_me: true,
        ..Room::default()
    };
    assert!(
        !super::assistant::counts_unread(&blocked, reading),
        "屏蔽会话即使有提及也不计数"
    );
}

#[test]
fn assistant_fold_state_is_stored_per_account_and_tolerates_bad_files() {
    use std::collections::BTreeMap;

    let dir = std::env::temp_dir().join(format!("ica-native-assistant-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut saved = BTreeMap::new();
    saved.insert("key-account-a".to_owned(), true);
    saved.insert("key-account-b".to_owned(), false);
    super::assistant::write_state(Some(&dir), &saved).expect("写入群助手状态");
    let loaded = super::assistant::read_state(Some(&dir));
    assert_eq!(loaded.get("key-account-a"), Some(&true));
    assert_eq!(loaded.get("key-account-b"), Some(&false));
    assert_eq!(loaded.len(), 2, "状态按账号键分开保存");

    std::fs::write(dir.join(super::assistant::STATE_FILE), b"not json").expect("写入坏文件");
    assert!(
        super::assistant::read_state(Some(&dir)).is_empty(),
        "损坏的状态文件退回默认折叠而不是阻断列表"
    );

    let blocked =
        std::env::temp_dir().join(format!("ica-native-assistant-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&blocked);
    std::fs::create_dir_all(blocked.join(super::assistant::STATE_FILE)).expect("占位目录");
    let result = super::assistant::write_state(Some(&blocked), &saved);
    assert!(result.is_err(), "保存失败要返回错误，界面才能保留旧状态");
    let _ = std::fs::remove_dir_all(&blocked);
    let _ = std::fs::remove_dir_all(&dir);
}
