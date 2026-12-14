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

fn pump(chat: &mut Chat) {
    chat.bridge.as_mut().unwrap().poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
}
