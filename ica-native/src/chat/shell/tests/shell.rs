use crate::App;
use crate::ica::IcaCommand;
use crate::model::{Chat, Message, Room};
use cpui::{Key, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};

#[test]
fn demo_guide_opens_only_the_chosen_sample_and_is_reachable_without_a_chat() {
    let mut h = Harness::with(Setup::new().size(1040, 700), App::default());
    let first = h.app.chat.main_room_index().unwrap();
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("先保留这份合成草稿");
    h.click(Role::Button, "离线演示");
    h.click(Role::MenuItem, "演示导览");
    assert_eq!(h.app.chat.main_room_index(), Some(first));
    h.click(Role::MenuItem, "合并转发与排版");
    assert_eq!(h.app.chat.room().name, "白描开发组");
    assert_eq!(h.app.chat.rooms[first].draft.text, "先保留这份合成草稿");

    h.resize(390, 720);
    h.key(Key::Escape);
    assert!(h.app.chat.main_room_index().is_none());
    h.click(Role::Button, "选项");
    h.click(Role::MenuItem, "演示导览");
    h.click(Role::MenuItem, "多图、回复与发送");
    assert_eq!(h.app.chat.main_room_index(), Some(first));
    assert_eq!(h.app.chat.room().draft.text, "先保留这份合成草稿");
    assert!(h.app.chat.bridge.is_none());
}

#[test]
fn escape_returns_to_the_account_list_without_losing_draft_or_unreads() {
    let (bridge, _) = crate::bridge::Bridge::simulated(2);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    let bridge = app.chat.bridge.as_ref().unwrap();
    for (account, version, rss, room) in [
        (1, "2.8.11", "43MB", "合成甲会话"),
        (2, "3.7.26", "81MB", "合成乙会话"),
    ] {
        let account = account.to_string();
        let sys_info = format!(
            "icalingua-bridge-oicq {version}\nRunning on Windows 不应显示的主机名\nResident Set Size {rss}\nHeap used 12.5MB\nLoad 0.57 0.48 0.57\nServer Node 24.22.3\n2 clients connected"
        );
        let json = serde_json::json!([{"uin": 23, "online": true, "sysInfo": sys_info}]);
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            &account,
            "onlineData",
            json,
        ));
        bridge.inject(crate::ica::BridgeEvent::from_protocol(
            &account,
            "setAllRooms",
            serde_json::json!([[{"roomId": -7, "roomName": room, "index": 0, "priority": 3, "unreadCount": 0, "utime": 1, "lastMessage": {}}]]),
        ));
    }
    cpui::doctest::update(|ctrl| cpui::App::update(&mut app, ctrl));
    let first = app
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .unwrap();
    app.chat.select(first);
    app.chat.rooms[first].manual_unread = true;
    app.chat.rooms[first].unread = 3;
    app.chat.rooms[first].reply = Some(
        Message {
            id: 7,
            author: "合成发言人".into(),
            text: "引用正文".into(),
            ..Default::default()
        }
        .as_reference(),
    );
    let mut h = Harness::with(Setup::new().size(960, 680), app);
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("保留这份草稿");
    h.click(Role::Button, "当前会话操作");
    h.key(Key::Escape);
    assert!(h.app.chat.main_room_index().is_some(), "先关闭菜单");
    assert!(h.app.chat.rooms[first].reply.is_some());
    h.shortcut(Shortcut::command('f'));
    h.key(Key::Escape);
    assert!(h.app.chat.rooms[first].reply.is_some(), "再关闭搜索");
    h.key(Key::Escape);
    assert!(
        h.app.chat.rooms[first].reply.is_none(),
        "解除回复不清空文字"
    );
    assert!(!h.key(Key::Escape).close_window);
    assert!(h.app.chat.main_room_index().is_none());
    h.get(Role::Label, "尚未打开会话");
    h.get(Role::Label, "从列表选择会话");
    h.get(Role::Label, "Bridge 2.8.11");
    h.get(Role::Label, "RSS 43MB");
    h.get(Role::Label, "服务端 Windows");
    h.get(Role::Label, "Heap 12.5MB");
    h.get(Role::Label, "Load 0.57 0.48 0.57");
    h.get(Role::Label, "Node 24.22.3");
    h.get(Role::Label, "客户端 2");
    assert!(h.find(Role::Label, "Bridge 3.7.26").is_none());
    assert!(h.find(Role::Label, "不应显示的主机名").is_none());
    assert!(h.find(Role::MultilineTextInput, "消息输入框").is_none());
    assert_eq!(h.app.chat.rooms[first].unread, 3);
    h.click(Role::Button, "合成甲会话");
    h.get(Role::MultilineTextInput, "消息输入框");
    assert_eq!(h.app.chat.rooms[first].draft.text, "保留这份草稿");
}

#[test]
fn empty_live_page_shows_current_bridge_service_status() {
    let (bridge, _) = crate::bridge::Bridge::simulated(1);
    bridge.inject(crate::ica::BridgeEvent::from_protocol(
        "1",
        "onlineData",
        serde_json::json!([{
            "uin": 10001,
            "online": true,
            "sysInfo": "icalingua-bridge-oicq 2.26.10\nRunning on Linux private-host 6.8\nResident Set Size 309.68MB\nHeap used 140.82MB\nLoad 0.57 0.48 0.57\nServer Node 24.22.3\n2 clients connected"
        }]),
    ));
    let mut chat = Chat::new(Some(bridge));
    pump(&mut chat);
    let h = Harness::with(
        Setup::new().size(920, 600),
        App {
            chat,
            ..Default::default()
        },
    );
    h.get(Role::Label, "在线");
    h.get(Role::Label, "Bridge 2.26.10");
    h.get(Role::Label, "服务端 Linux");
    h.get(Role::Label, "RSS 309.68MB");
    h.get(Role::Label, "Heap 140.82MB");
    h.get(Role::Label, "Load 0.57 0.48 0.57");
    h.get(Role::Label, "Node 24.22.3");
    h.get(Role::Label, "客户端 2");
    assert!(h.find(Role::Label, "private-host").is_none());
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
    let [super::preview::Run::Text(preview)] = preview.0.as_slice() else {
        panic!("提及应合入一段摘要文字");
    };
    assert_eq!(preview.chars().count(), 80);
    assert!(preview.ends_with("@小"), "{preview}");
    assert!(
        !preview.contains('<') && !preview.contains("IcaAt"),
        "{preview}"
    );
}

#[test]
fn preview_character_limit_leaves_qq_face_markers_whole() {
    use super::preview::Run;

    let prefix = "前".repeat(79);
    let known = super::preview::excerpt(&format!("{prefix}[Face: 212]后"));
    assert!(
        matches!(known.0.as_slice(), [Run::Text(text), Run::Face(212)] if text == &prefix),
        "已知表情应完整占用最后一个摘要字符"
    );
    let unknown = super::preview::excerpt(&format!("{prefix}[Face: 54321]后"));
    assert!(
        matches!(unknown.0.as_slice(), [Run::Text(text)] if text == &prefix),
        "未知表情回退不能在边界处留下半截标记"
    );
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

/// 短群摘要完整显示时，发言人仍是强调色且从文本左缘开始，摘要必须从发言人之后开始绘制；
/// CPUI 0.4.0 把同字体相邻非 ASCII 分段叠画在组首，会把正文盖到发言人上。
#[test]
fn short_group_preview_keeps_speaker_and_summary_separate() {
    let mut app = App::default();
    app.chat.rooms = vec![
        Room {
            id: 1,
            name: "读书".into(),
            remote_id: 1,
            priority: 3,
            activity_ms: 1_700_000_000_000,
            ..Room::default()
        },
        Room {
            id: 2,
            name: "设计讨论组".into(),
            remote_id: -2,
            avatar: "设".into(),
            color: 0x4789af,
            group: true,
            priority: 3,
            activity_ms: 1_700_000_060_000,
            messages: vec![Message {
                author: "小明".into(),
                avatar: "小".into(),
                sender_id: 7,
                text: "收到，马上处理".into(),
                time: "12:30".into(),
                timestamp_ms: 1_700_000_060_000,
                ..Default::default()
            }],
            ..Room::default()
        },
    ];
    let h = Harness::with(Setup::new().size(930, 680).theme(cpui::Theme::dark()), app);
    let preview = h.get(Role::Label, "小明：收到，马上处理").rect();
    let snapshot = h.snapshot();
    let width = snapshot.width as usize;
    let left = preview.x.floor().max(0.0) as usize;
    let right = ((preview.x + preview.w).ceil() as usize).min(width);
    let (top, bottom) = (
        preview.y.floor().max(0.0) as usize,
        ((preview.y + preview.h).ceil() as usize).min(snapshot.height as usize),
    );
    let (mut accent_right, mut muted_left) = (0usize, usize::MAX);
    let mut accent_count = 0;
    let mut muted_count = 0;
    for y in top..bottom {
        for x in left..right {
            let pixel = snapshot.pixels[y * width + x];
            let (r, g, b) = ((pixel >> 16) & 0xff, (pixel >> 8) & 0xff, pixel & 0xff);
            if b.saturating_sub(r) > 35 && b > g {
                accent_right = accent_right.max(x);
                accent_count += 1;
            } else if r.abs_diff(g) <= 8 && b.abs_diff(g) <= 14 && g >= 64 {
                muted_left = muted_left.min(x);
                muted_count += 1;
            }
        }
    }
    assert!(accent_count > 20, "发言人强调色应实际绘制：{preview:?}");
    assert!(muted_count > 20, "摘要次要色应实际绘制：{preview:?}");
    // 只比较两种文字的相对绘制位置，不依赖字体度量或固定像素坐标。
    assert!(
        accent_right < muted_left,
        "强调色发言人应完整位于次要色摘要左侧：强调色最右 {accent_right}，次要色最左 {muted_left}，文本框 {preview:?}"
    );
}

#[test]
fn room_preview_keeps_newest_speaker_when_history_arrives_out_of_order() {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "交错历史".into(),
        remote_id: -1,
        group: true,
        priority: 3,
        // 历史页可能在实时消息之后回填；列表仍应显示时间更新的发言人。
        messages: vec![
            Message {
                id: 20,
                author: "新发言人".into(),
                sender_id: 20,
                text: "较新的消息".into(),
                timestamp_ms: 2_000,
                ..Default::default()
            },
            Message {
                id: 10,
                author: "旧发言人".into(),
                sender_id: 10,
                text: "较旧的历史".into(),
                timestamp_ms: 1_000,
                ..Default::default()
            },
        ],
        ..Room::default()
    }];
    let h = Harness::with(Setup::new().size(930, 680).theme(cpui::Theme::dark()), app);
    h.get(Role::Label, "新发言人：较新的消息");
    assert!(h.find(Role::Label, "旧发言人：较旧的历史").is_none());
}

#[test]
fn own_room_preview_keeps_the_same_label_when_summary_becomes_history() {
    let mut app = App::default();
    let utime = 1_760_000_000_000;
    let make_summary = |sender: i64, text: &str| {
        let data = serde_json::json!({"username":"You", "userId":sender, "content":text});
        crate::bridge::messages::summary(&serde_json::from_value(data).unwrap(), utime, Some(7))
    };
    app.chat.rooms = vec![
        Room {
            id: -11,
            remote_id: -11,
            name: "本人群聊".into(),
            group: true,
            priority: 3,
            snapshot: make_summary(7, "自己的消息"),
            ..Default::default()
        },
        Room {
            id: -12,
            remote_id: -12,
            name: "另一群聊".into(),
            group: true,
            priority: 3,
            snapshot: make_summary(8, "别人的消息"),
            ..Default::default()
        },
    ];
    let mut h = Harness::with(Setup::new().size(960, 680), app);
    h.get(Role::Label, "我：自己的消息");
    h.get(Role::Label, "You：别人的消息");

    h.click(Role::Button, "本人群聊");
    let wire = serde_json::json!({"_id":"mine-demo", "senderId":7, "username":"You",
        "content":"自己的消息", "time":1_760_000_000});
    crate::bridge::messages::push(
        &mut h.app.chat.rooms[0],
        serde_json::from_value(wire).unwrap(),
        Some(7),
        &mut 100,
        -11,
        &Default::default(),
    );
    h.settle();
    assert!(h.app.chat.rooms[0].snapshot.is_none());
    h.get(Role::Label, "我：自己的消息");
    h.get(Role::Label, "You：别人的消息");
}

#[test]
fn room_preview_paints_inline_qq_faces_without_covering_the_chinese_text() {
    let mut app = App::default();
    app.chat.rooms = vec![
        Room {
            id: 2,
            name: "当前会话".into(),
            remote_id: 2,
            priority: 3,
            ..Room::default()
        },
        Room {
            id: 1,
            name: "合成讨论组".into(),
            remote_id: -1,
            group: true,
            priority: 3,
            unread: 3,
            messages: vec![Message {
                author: "小明".into(),
                sender_id: 7,
                text: "收到[Face: 212][Face: 14]处理".into(),
                time: "12:30".into(),
                ..Default::default()
            }],
            ..Room::default()
        },
    ];
    let h = Harness::with(Setup::new().size(930, 680).theme(cpui::Theme::dark()), app);
    let first = h.get(Role::Image, "托腮").rect();
    let second = h
        .get(Role::Image, crate::chat::composer::faces::name(14).unwrap())
        .rect();
    let head = h.get(Role::Label, "小明：收到").rect();
    let tail = h.get(Role::Label, "处理").rect();
    assert!(head.x + head.w <= first.x && first.x + first.w <= second.x);
    assert!(second.x + second.w <= tail.x && (tail.y - head.y).abs() < 1.);
    h.get(Role::Label, "12:30");
    h.get(Role::Label, "3");

    let snapshot = h.snapshot();
    let pixels_in = |rect: cpui::Rect, matches: fn(u32, u32, u32) -> bool| {
        let mut xs = Vec::new();
        for y in rect.y.ceil() as usize..(rect.y + rect.h).floor() as usize {
            for x in rect.x.ceil() as usize..(rect.x + rect.w).floor() as usize {
                let p = snapshot.pixels[y * snapshot.width as usize + x];
                if matches((p >> 16) & 255, (p >> 8) & 255, p & 255) {
                    xs.push(x);
                }
            }
        }
        xs
    };
    let accent = pixels_in(head, |r, g, b| b.saturating_sub(r) > 35 && b > g);
    let muted = |r: u32, g: u32, b: u32| r.abs_diff(g) <= 8 && b.abs_diff(g) <= 14 && g >= 64;
    let opening = pixels_in(head, muted);
    assert!(accent.len() > 20 && opening.len() > 10 && pixels_in(tail, muted).len() > 10);
    assert!(
        accent.iter().max() < opening.iter().min(),
        "正文不能叠画到发言人上"
    );
    for image in [first, second] {
        let warm = pixels_in(image, |r, g, b| {
            r > 130 && r.saturating_sub(b) > 35 && g > b
        });
        assert!(warm.len() > 20, "语义节点内应有表情图片的像素：{image:?}");
    }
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
    assert!(h.find(Role::Label, "QQ 1").is_none());
    h.click(Role::Button, "账号菜单");
    h.get(Role::MenuItem, "QQ 1");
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
    // 快捷优先级与免打扰共用同一套 priority/muted 语义，取消免打扰回到 3 级。
    for (label, priority, muted) in [("5 级", 5, false), ("1 级", 1, true)] {
        h.click(Role::Button, "会话选项");
        h.click(Role::MenuItem, "提醒级别");
        h.click(Role::MenuItem, label);
        h.settle();
        let room = &h.app.chat.rooms[0];
        assert_eq!((room.priority, room.muted), (priority, muted), "{label}");
    }
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "取消免打扰");
    h.settle();
    assert_eq!(
        (h.app.chat.rooms[0].priority, h.app.chat.rooms[0].muted),
        (3, false)
    );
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

fn names(chat: &crate::model::Chat) -> Vec<&str> {
    chat.rooms.iter().map(|room| room.name.as_str()).collect()
}

#[test]
fn offline_room_scenes_exercise_assistant_filters_and_date_cleanup() {
    let mut h = Harness::with(Setup::new().size(960, 680), App::default());
    assert_eq!(h.app.chat.room().name, "周末散步社");
    assert!(h.find(Role::Button, "邮局·失物").is_none());
    h.click(Role::Button, "群助手 · 3");
    h.settle();
    h.get(Role::Button, "邮局·失物");

    h.click(Role::TextInput, "搜索会话");
    h.type_text("邮局");
    h.click(Role::Button, "私聊");
    assert!(h.find(Role::Button, "邮局·大厅").is_none());
    assert!(h.find(Role::Button, "群助手 · 3").is_none());
    h.click(Role::Button, "群聊");
    h.get(Role::Label, "999+");
    h.get(Role::Label, "125");
    assert!(
        h.find(Role::Label, "7").is_none(),
        "仅提及的普通未读不显示徽标"
    );
    h.click(Role::Button, "未读");
    h.get(Role::Button, "群助手 · 2");
    h.get(Role::Button, "邮局·值班");
    h.get(Role::Button, "邮局·公告");
    assert!(h.find(Role::Button, "邮局·失物").is_none());
    h.click(Role::Button, "未读");

    let cleanup = |h: &mut Harness<App>, days| {
        h.click(Role::Button, "会话管理");
        h.click(Role::MenuItem, &format!("清理 {days} 天无新消息的会话"));
        h.settle();
    };
    cleanup(&mut h, 30);
    h.click(Role::Button, "取消");
    assert!(names(&h.app.chat).contains(&"邮局·旧回执"));
    cleanup(&mut h, 30);
    h.click(Role::Button, "确认");
    h.settle();
    assert!(!names(&h.app.chat).contains(&"邮局·旧回执"));
    h.get(Role::Button, "邮局·旧批次");

    cleanup(&mut h, 7);
    h.click(Role::Button, "确认");
    h.settle();
    assert!(!names(&h.app.chat).contains(&"邮局·旧批次"));
    h.get(Role::Button, "邮局·大厅");
    h.get(Role::Button, "邮局·失物");
    assert_eq!(
        h.app.chat.room().name,
        "周末散步社",
        "清理不切走仍有效的主会话"
    );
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
fn room_menu_puts_copy_actions_first_and_copies_the_visible_room_identity() {
    let mut app = App::default();
    app.chat.rooms[0].name = "离线复制演示".into();
    app.chat.rooms[0].remote_id = -4567;
    let mut h = Harness::with(Setup::new().size(920, 640), app);
    h.click(Role::Button, "会话选项");
    let id = h.get(Role::MenuItem, "复制 ID").rect().y;
    let name = h.get(Role::MenuItem, "复制名称").rect().y;
    let next = h.get(Role::MenuItem, "高级检索与漫游").rect().y;
    assert!(id < name && name < next);
    assert!(h.find(Role::MenuItem, "复制").is_none());
    let copied = h.click(Role::MenuItem, "复制 ID");
    assert_eq!(copied.clipboard.as_deref(), Some("4567"));
    h.click(Role::Button, "会话选项");
    let copied = h.click(Role::MenuItem, "复制名称");
    assert_eq!(copied.clipboard.as_deref(), Some("离线复制演示"));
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
        "authSucceed",
        serde_json::json!([{"notifyMode":true,"syncNotificationSettings":true}]),
    ));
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
        Ok(IcaCommand::SocketApiCallTracked { event, .. }) if event == "updateRoom"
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
                "event": "updateRoom", "requestId": h.app.chat.shell.navigation.pending[0].request.request_id,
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

    // 通知设置失败：本地没有乐观写入，失败后应保留另一端刚推来的设置。
    h.app.chat.status.clear();
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "消息通知");
    h.click(Role::MenuItem, "免打扰");
    h.advance(std::time::Duration::from_millis(300));
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SocketApiCallTracked { event, .. }) if event == "setRoomNotifyMode"
    ));
    let mut other = bridge_room(-7, "示例群", 100, Some(2));
    other["priority"] = serde_json::json!(1);
    h.app
        .chat
        .bridge
        .as_ref()
        .unwrap()
        .inject(crate::ica::BridgeEvent::from_protocol(
            "1",
            "updateRoom",
            serde_json::json!([other, false]),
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
                "event": "setRoomNotifyMode", "requestId": h.app.chat.shell.navigation.pending[0].request.request_id,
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
    assert_eq!(after, (2, 1, true));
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
            "authSucceed",
            serde_json::json!([{"notifyMode":true,"syncNotificationSettings":true}]),
        ));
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
fn notification_sync_matches_request_and_preserves_authoritative_updates() {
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
            Some(IcaCommand::SocketApiCallTracked { event, expect_ack: true, .. }) if event == "syncNotificationSettings"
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
    let first = h.app.chat.shell.navigation.syncing[0].request_id;
    // 另一端的设置广播不随本次同步失败回滚。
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
            "event": "syncNotificationSettings", "requestId": first,
            "ack": [{ "ok": true, "syncedGroups": 9 }]
        }),
    );
    assert!(h.app.chat.shell.navigation.is_syncing(1));
    assert!(!h.app.chat.status.contains("已同步"));

    // 失败回执：保留推送并给出可读原因，不显示原始报错。
    inject(
        &mut h,
        "1",
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings", "requestId": first,
            "ack": [{ "ok": false, "syncedGroups": 0, "error": "当前协议适配器不支持同步 QQ 通知设置" }]
        }),
    );
    assert!(!h.app.chat.shell.navigation.is_syncing(1));
    let restored = (
        h.app.chat.rooms[index].notify_mode,
        h.app.chat.rooms[index].priority,
        h.app.chat.rooms[index].muted,
    );
    assert_eq!(restored, (4, 1, true), "失败后保留权威推送");
    assert!(h.app.chat.status.contains("同步 QQ 通知设置失败"));
    assert!(h.app.chat.status.contains("不支持"));

    // 成功回执：保留途中落地的变化并报告更新了多少群。
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.advance(std::time::Duration::from_millis(300));
    while commands[0].try_recv().is_ok() {}
    let second = h.app.chat.shell.navigation.syncing[0].request_id;
    inject(
        &mut h,
        "1",
        "socketApiResponse",
        serde_json::json!({"event":"syncNotificationSettings","requestId":first,"ack":[{"ok":true}]}),
    );
    assert!(h.app.chat.shell.navigation.is_syncing(1));
    let mut changed = bridge_room(-7, "示例群", now, Some(2));
    changed["priority"] = serde_json::json!(1);
    inject(&mut h, "1", "updateRoom", serde_json::json!([changed]));
    inject(
        &mut h,
        "1",
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings", "requestId": second,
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

    // 命令失败（含 ACK 超时）：只清掉等待，迟到回包不再生效。
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "同步 QQ 通知设置");
    h.advance(std::time::Duration::from_millis(300));
    let mut changed = bridge_room(-7, "示例群", now, Some(4));
    changed["priority"] = serde_json::json!(1);
    inject(&mut h, "1", "updateRoom", serde_json::json!([changed]));
    let third = h.app.chat.shell.navigation.syncing[0].request_id;
    inject(
        &mut h,
        "1",
        "commandFailed",
        serde_json::json!({ "kind": "socketApiCall", "event": "syncNotificationSettings", "requestId": third, "message": "ACK 等待超时" }),
    );
    assert!(!h.app.chat.shell.navigation.is_syncing(1));
    assert_eq!(h.app.chat.rooms[index].notify_mode, 4, "超时不回滚");
    assert!(h.app.chat.status.contains("同步 QQ 通知设置失败"));
    assert!(h.app.chat.status.contains("等待回执超时"));
    let status = h.app.chat.status.clone();
    inject(
        &mut h,
        "1",
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings", "requestId": third,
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
            IcaCommand::SocketApiCallTracked { event, .. } if event == "setRoomNotifyMode"
        ) {
            requested = true;
        }
    }
    assert!(requested, "用户修改仍然提交给 Bridge");
    let mut changed = bridge_room(-7, "示例群", now, Some(4));
    changed["priority"] = serde_json::json!(1);
    inject(&mut h, "updateRoom", serde_json::json!([changed]));
    assert_eq!(h.app.chat.rooms[0].notify_mode, 4);

    let current = h.app.chat.shell.navigation.syncing[0].request_id;
    // 失败的同步回执不能覆盖用户刚才的修改。
    inject(
        &mut h,
        "socketApiResponse",
        serde_json::json!({
            "event": "syncNotificationSettings", "requestId": current,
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
    assert!(h.app.chat.status.contains("已保留当前设置"));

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
    use crate::preferences::Reading;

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
    assert_eq!(
        h.app
            .chat
            .rooms
            .iter()
            .find(|room| room.name == "提及群")
            .unwrap()
            .unread,
        0,
        "忽略后不再计未读"
    );
    assert!(h.find(Role::Button, "群助手 · 1").is_some());
    assert!(h.find(Role::Button, "通知群").is_some(), "展开状态保持");
    h.click(Role::Button, "会话管理");
    h.click(Role::MenuItem, "恢复 提及群");
    h.settle();
    assert!(h.find(Role::Button, "群助手 · 2").is_some());
    assert!(h.find(Role::Button, "提及群").is_some());

    // 仅提及群按群助手规则屏蔽普通未读和 @全体，@我 仍可穿透；屏蔽群即使 @我 也不计入。
    let reading = Reading {
        notify_level: 1,
        ..Reading::default()
    };
    let mut mention_only = Room {
        group: true,
        notify_mode: 2,
        priority: 1,
        muted: true,
        unread: 3,
        ..Room::default()
    };
    assert!(!super::assistant::counts_unread(&mention_only, reading));
    mention_only.at_all = true;
    assert!(super::assistant::counts_unread(&mention_only, reading));
    let quiet_all = Reading {
        mute_all: true,
        ..reading
    };
    assert!(!super::assistant::counts_unread(&mention_only, quiet_all));
    mention_only.at_me = true;
    assert!(super::assistant::counts_unread(&mention_only, reading));
    assert!(super::assistant::counts_unread(&mention_only, quiet_all));
    let blocked = Room {
        group: true,
        notify_mode: 3,
        priority: 5,
        unread: 3,
        at_me: true,
        ..Room::default()
    };
    assert!(!super::assistant::counts_unread(&blocked, reading));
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

#[test]
fn unread_badges_keep_three_digits_and_cap_above_999() {
    assert_eq!(super::sidebar::badge_label(100), "100");
    assert_eq!(super::sidebar::badge_label(999), "999");
    assert_eq!(super::sidebar::badge_label(1000), "999+");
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
fn narrow_detached_group_header_hides_inline_tools() {
    let mut h = Harness::with(Setup::new().size(760, 640), crate::App::default());
    let pop = h.click(Role::Button, "独立窗口打开").open_windows[0].0;
    h.ctx.set_windows(pop, &[Window::MAIN, pop]);
    h.resize(578, 640);
    assert!(
        h.find(Role::Button, "群文件").is_none(),
        "窄独立窗应将群工具收进会话选项"
    );
    h.resize(760, 640);
    assert!(
        h.find(Role::Button, "群文件").is_some(),
        "宽独立窗仍应显示群工具快捷入口"
    );
}

#[test]
fn inline_group_tools_requires_sufficient_chat_header_width() {
    assert!(!super::actions::inline_tools_for(619.0));
    assert!(super::actions::inline_tools_for(620.0));
}

#[test]
fn long_messages_stay_inside_the_resized_chat_pane() {
    let mut app = App::default();
    app.chat.shell.layout_loaded = true;
    app.chat.shell.list_width = Some(466.0);
    let text = "宽窗口中的连续长消息应当随聊天区宽度换行。".repeat(9);
    app.chat.room_mut().messages = (1..=2)
        .map(|id| Message {
            id,
            sender_id: 7,
            author: "小明".into(),
            timestamp_ms: 1_700_000_000_000,
            text: if id == 1 {
                "开头".into()
            } else {
                text.clone()
            },
            ..Default::default()
        })
        .collect();
    let mut h = Harness::with(Setup::new().size(1700, 1320), app);
    h.resize(1446, 1320);
    for _ in 0..3 {
        h.frame();
        let body = h.get(Role::Label, &text).rect();
        assert!(
            body.w > 640.0 && body.x + body.w <= 1446.0,
            "宽屏正文：{body:?}"
        );
        let more = h
            .all(Role::Button)
            .into_iter()
            .filter(|button| button.name() == Some("消息操作"))
            .nth(1)
            .expect("连发消息应保留操作按钮")
            .rect();
        assert!(
            more.x >= body.x + body.w && more.x + more.w <= 1446.0,
            "连发操作：{more:?}"
        );
        for label in ["会话选项", "发送消息"] {
            let rect = h.get(Role::Button, label).rect();
            assert!(rect.x + rect.w <= 1446.0, "{label} 越过窗口右侧：{rect:?}");
        }
    }
}

#[test]
fn main_header_uses_chat_column_width_for_group_tools() {
    // 固定显式会话栏宽度，避免首帧 load_layout 在测试中把它重置为自适应宽度。
    let mut app = crate::App::default();
    app.chat.shell.layout_loaded = true;
    app.chat.shell.list_width = Some(520.0);
    let h = Harness::with(Setup::new().size(1000, 640), app);
    assert!(
        h.find(Role::Button, "群文件").is_none(),
        "会话栏较宽、聊天栏不足 620px 时应把群工具收进会话选项"
    );

    let mut app = crate::App::default();
    app.chat.shell.layout_loaded = true;
    app.chat.shell.list_width = Some(220.0);
    let h = Harness::with(Setup::new().size(1000, 640), app);
    assert!(
        h.find(Role::Button, "群文件").is_some(),
        "同一主窗宽度下聊天栏足够宽时仍应内联群工具"
    );
}

#[test]
fn main_narrow_header_keeps_group_tools_in_the_menu() {
    let mut h = Harness::with(Setup::new().size(719, 640), crate::App::default());
    assert!(
        h.find(Role::Button, "群文件").is_none(),
        "主窗窄布局应保持群工具菜单入口，避免 720px 响应断点前后反复切换"
    );
    h.click(Role::Button, "会话选项");
    assert!(
        h.find(Role::MenuItem, "群文件").is_some(),
        "收进窄布局菜单的群工具仍应可从会话选项触达"
    );
}

#[test]
fn shell_keeps_the_narrow_mode_stable_around_the_resize_breakpoint() {
    let mut shell = super::Shell::default();
    assert!(!shell.narrow_mode(900.0));
    assert!(shell.narrow_mode(719.0));
    assert!(shell.narrow_mode(740.0));
    assert!(!shell.narrow_mode(760.0));
}
