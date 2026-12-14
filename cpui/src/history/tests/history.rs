use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};

use crate::model::{Chat, Message, Picture, Room};

struct Timeline(Chat);

impl App for Timeline {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        crate::preferences::sync(ui, &mut self.0);
        super::show(ui, &mut self.0);
    }
}

fn message(id: u64) -> Message {
    Message {
        id,
        author: "Ali".into(),
        avatar: "A".into(),
        time: "12:00".into(),
        text: format!(
            "message {id}{}",
            " · first line\nsecond line".repeat((id % 3) as usize)
        ),
        ..Default::default()
    }
}

#[test]
fn switching_rooms_keeps_the_reading_anchor_until_returning_to_latest() {
    let rooms = [1, 2].map(|id| Room {
        id,
        messages: (10..210).map(message).collect(),
        ..Default::default()
    });
    let chat = Chat {
        rooms: rooms.into(),
        ..Chat::connecting()
    };
    let mut h = Harness::with(Setup::new().size(520, 420), Timeline(chat));
    h.scroll_at((200.0, 180.0), 0.0, -920.0);
    h.settle();
    let anchor = h
        .all(Role::Label)
        .into_iter()
        .find(|label| {
            label.name().is_some_and(|s| s.starts_with("message "))
                && (30.0..300.0).contains(&label.rect().y)
        })
        .expect("屏幕内有消息正文");
    h.app.0.select(1);
    h.frame();
    assert!(h.find(Role::Label, &message(209).text).is_some());

    let room = &mut h.app.0.rooms[0];
    room.messages.splice(..0, (1..10).map(message));
    room.messages.push(message(210));
    room.unread = 1;
    h.app.0.select(0);
    h.frame();
    h.settle();
    let restored = h.get(Role::Label, anchor.name().unwrap());
    assert!((restored.rect().y - anchor.rect().y).abs() <= 1.0);
    assert_eq!(h.app.0.room().unread, 1);

    h.click(Role::Button, "1 条新消息");
    h.settle();
    assert_eq!(h.app.0.room().unread, 0);
    assert!(h.find(Role::Label, &message(210).text).is_some());
}

#[test]
fn retrying_an_image_keeps_the_caption_anchored_and_other_pictures_available() {
    // 只解析匿名测试地址；无 Bridge，状态变化全部由内存夹具模拟。
    let remote = crate::media::Remote::parse(
        "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=demo&rkey=old",
    )
    .unwrap();
    let mut chat = Chat::connecting();
    let mut mixed = message(3);
    mixed.images = vec![
        Picture::local(&include_bytes!("../../demo/city.png")[..]),
        Picture {
            remote: Some(remote),
            ..Default::default()
        },
    ];
    chat.rooms.push(Room {
        id: 1,
        messages: vec![mixed, message(4), message(5), message(6)],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(380, 450), Timeline(chat));
    h.scroll_at((120.0, 160.0), 0.0, -2000.0);
    h.settle();
    let caption = h.get(Role::Label, "message 3").rect().y;
    assert!(h.find(Role::Button, "加载图片 2/2").is_some());
    h.app.0.room_mut().messages[0].images[1].loading = true;
    h.frame();
    assert!(h.find(Role::Button, "加载图片 2/2").is_none());
    let second = &mut h.app.0.room_mut().messages[0].images[1];
    second.loading = false;
    second.error = Some("暂时不可用");
    h.frame();
    assert!(h.find(Role::Button, "重试加载 2/2").is_some());
    assert!(h.find(Role::Image, "消息图片 1/2").is_some());
    let second = &mut h.app.0.room_mut().messages[0].images[1];
    second.error = None;
    second.bytes = Some((&include_bytes!("../../demo/summit.png")[..]).into());
    h.frame();
    assert!(h.find(Role::Image, "消息图片 2/2").is_some());
    assert!((h.get(Role::Label, "message 3").rect().y - caption).abs() < 1.0);
}

#[test]
fn only_focused_following_rooms_advance_the_read_watermark() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 10,
        messages: vec![message(1)],
        ..Default::default()
    });
    let mut h = Harness::new(Timeline(chat));
    h.ctx.set_window_focused(false);
    let room = h.app.0.room_mut();
    room.unread = 1;
    room.at_me = true;
    room.activity_ms = 1234;
    room.messages.push(message(2));
    h.frame();
    assert_eq!(h.app.0.room().unread, 1);
    h.app.0.room_mut().manual_unread = true;
    h.ctx.set_window_focused(true);
    h.frame();
    assert_eq!(h.app.0.room().unread, 1);
    h.app.0.room_mut().manual_unread = false;
    h.frame();
    let room = h.app.0.room();
    assert_eq!(
        (room.unread, room.at_me, room.read_through_ms),
        (0, false, 1234)
    );
}

#[test]
fn inline_faces_mentions_and_web_links_keep_their_distinct_actions() {
    let mut chat = Chat::connecting();
    let mut item = message(42);
    item.text = "<IcaAt qq=23>@A&amp;B</IcaAt> [Face: 14] <IcalinguaAt qq=24>%40C</IcalinguaAt>见 https://example.org/guide，继续。".into();
    chat.rooms.push(Room {
        id: 11,
        group: true,
        messages: vec![item],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(420, 480), Timeline(chat));
    assert!(h.find(Role::Link, "@A&B").is_some());
    assert!(h.find(Role::Link, "@C").is_some());
    assert!(h.only(Role::Image).rect().w > 0.0);
    h.click(Role::Link, "https://example.org/guide");
    h.settle();
    assert!(h.find(Role::Button, "浏览器打开").is_some());
    let out = h.click(Role::Button, "复制链接");
    assert_eq!(out.clipboard.as_deref(), Some("https://example.org/guide"));
}

#[test]
fn clicking_a_quote_keeps_the_reply_draft_and_reveals_the_local_source() {
    let mut chat = Chat::connecting();
    let mut messages: Vec<_> = (1..90).map(message).collect();
    messages[0].remote_id = "source".into();
    let last = messages.last_mut().unwrap();
    last.quote = Some("Earlier message".into());
    last.quote_id = Some("source".into());
    chat.rooms.push(Room {
        id: 1,
        messages,
        ..Default::default()
    });
    chat.room_mut().draft.text = "pending".into();
    let mut h = Harness::with(Setup::new().size(440, 480), Timeline(chat));
    h.click(Role::Label, "Earlier message");
    h.settle();
    assert!(h.get(Role::Label, &message(1).text).rect().y < 240.0);
    assert_eq!(h.app.0.room().draft.text, "pending");
}

#[test]
fn text_menu_targets_the_chosen_message_not_the_last_one() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: (1..=3).map(message).collect(),
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(390, 540), Timeline(chat));
    let body = message(2).text;
    h.secondary_click(Role::Label, &body);
    let copied = h.click(Role::MenuItem, "复制文本");
    assert_eq!(copied.clipboard.as_deref(), Some(body.as_str()));
    h.secondary_click(Role::Label, &body);
    h.click(Role::MenuItem, "回复");
    let reply = h.app.0.room().reply.as_ref().unwrap();
    assert_eq!(reply.id, 2);
    assert!(h.app.0.focus_composer);
}

#[test]
fn group_message_menu_triggers_set_essence_only_for_remote_group_messages() {
    let mut chat = Chat::connecting();
    let mut m = message(1);
    m.remote_id = "remote-ess-1".into();
    chat.rooms.push(Room {
        id: 1,
        remote_id: -99,
        group: true,
        messages: vec![m.clone()],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(420, 480), Timeline(chat));
    h.secondary_click(Role::Label, &m.text);
    h.click(Role::MenuItem, "设为群精华");
    let key = crate::directory::Key::of(h.app.0.room());
    assert_eq!(
        h.app.0.directory.extras.essence[&key].items[0].msg_id,
        "remote-ess-1"
    );

    let mut private_chat = Chat::connecting();
    private_chat.rooms.push(Room {
        id: 2,
        remote_id: 99,
        group: false,
        messages: vec![m.clone()],
        ..Default::default()
    });
    let mut ph = Harness::with(Setup::new().size(420, 480), Timeline(private_chat));
    ph.secondary_click(Role::Label, &m.text);
    assert!(ph.find(Role::MenuItem, "设为群精华").is_none());
}

#[test]
fn only_pictures_without_a_result_are_auto_requested() {
    // 已加载、加载中、失败和已移出缓存的槽位都不再自动请求，否则会按帧反复下载。
    let remote = crate::media::Remote::parse("https://gchat.qpic.cn/download?fileid=demo").unwrap();
    let remote = Picture {
        remote: Some(remote),
        ..Default::default()
    };
    assert!(super::media::auto_ready(&remote));
    for done in [
        Picture {
            loading: true,
            ..remote.clone()
        },
        Picture {
            preview: Some(([7].as_slice()).into()),
            ..remote.clone()
        },
        Picture {
            bytes: Some(([7].as_slice()).into()),
            ..remote.clone()
        },
        Picture {
            error: Some("图片已移出缓存"),
            ..remote.clone()
        },
    ] {
        assert!(!super::media::auto_ready(&done));
    }
    assert!(!super::media::auto_ready(&Picture::local(
        &include_bytes!("../../demo/city.png")[..]
    )));
}

// 只注册内存会话并确认身份，不建立任何连接；图片传输在测试构建里直接失败。
fn connected_chat() -> Chat {
    let (bridge, _commands) = crate::bridge::Bridge::simulated(1);
    for (name, payload) in [
        (
            "onlineData",
            serde_json::json!([{"uin": 1, "online": true}]),
        ),
        (
            "setAllRooms",
            serde_json::json!([[{
                "roomId": -7, "roomName": "示例群", "index": 0, "unreadCount": 0,
                "priority": 1, "utime": 1, "lastMessage": {}
            }]]),
        ),
    ] {
        bridge.inject(crate::ica::BridgeEvent::from_protocol("1", name, payload));
    }
    let mut chat = Chat::new(Some(bridge));
    let found = |chat: &Chat| {
        chat.rooms
            .iter()
            .position(|room| room.account == 1 && room.remote_id == -7)
    };
    for _ in 0..200 {
        if found(&chat).is_some() {
            break;
        }
        pump(&mut chat);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let index = found(&chat).expect("会话快照应创建群会话");
    chat.selected = index;
    chat
}

fn pump(chat: &mut Chat) -> bool {
    let bridge = chat.bridge.as_mut().unwrap();
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    )
}

#[test]
fn visible_pictures_load_without_a_click_and_stop_auto_retrying_after_a_failure() {
    let remote = crate::media::Remote::parse(
        "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=demo&rkey=old",
    )
    .unwrap();
    let mut chat = connected_chat();
    let index = chat.selected;
    chat.rooms[index].messages = vec![Message {
        id: 1,
        images: vec![Picture {
            remote: Some(remote),
            ..Default::default()
        }],
        ..message(1)
    }];
    let room_id = chat.rooms[index].id;
    let picture = |chat: &Chat| {
        chat.rooms
            .iter()
            .find(|room| room.id == room_id)
            .expect("会话仍在")
            .messages[0]
            .images[0]
            .clone()
    };
    let mut h = Harness::with(Setup::new().size(380, 460), Timeline(chat));
    // 转圈会持续请求重绘，只画一帧即可看到自动请求已经发出。
    h.frame();
    // 进入视口即提交，不需要点按；占位仍是加载中的转圈。
    assert!(picture(&h.app.0).loading);
    assert!(h.app.0.status.is_empty());
    // 测试构建的传输立即失败，交给加载器落成错误。
    for _ in 0..200 {
        if !picture(&h.app.0).loading {
            break;
        }
        pump(&mut h.app.0);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.frame();
    let pic = picture(&h.app.0);
    assert!(pic.error.is_some() && !pic.loading);
    assert!(h.find(Role::Button, "重试加载").is_some());
    // 失败槽位不再自动重试，也不写提示条；重试仍由用户点按发起。
    h.frame();
    h.frame();
    assert!(!picture(&h.app.0).loading);
    assert!(h.app.0.status.is_empty());
    h.click(Role::Button, "重试加载");
    assert!(picture(&h.app.0).loading);
}

#[test]
fn sender_avatar_right_click_offers_member_actions_instead_of_the_message_menu() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        remote_id: -99,
        group: true,
        messages: vec![Message {
            id: 1,
            sender_id: 23,
            author: "赵四".into(),
            avatar: "赵".into(),
            text: "留个记号".into(),
            time: "12:00".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(460, 480), Timeline(chat));
    // 头像是纯文字标签，非可选中的文字会把指针交给头像那一行。
    h.secondary_click(Role::Label, "赵");
    assert!(h.find(Role::MenuItem, "成员资料").is_some());
    assert!(h.find(Role::MenuItem, "TA 的发言记录").is_some());
    assert!(h.find(Role::MenuItem, "复制文本").is_none());
    assert!(h.find(Role::MenuItem, "删除消息").is_none());
}

#[test]
fn unread_boundary_breaks_grouping_and_jump_keeps_unread() {
    let mut chat = Chat::connecting();
    let messages = (1..=4)
        .map(|id| {
            let mut item = message(id);
            item.sender_id = 23;
            item.timestamp_ms = id as i64 * 1000;
            item
        })
        .collect();
    chat.rooms.push(Room {
        id: 1,
        messages,
        unread: 2,
        read_through_ms: 2000,
        activity_ms: 4000,
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(460, 520), Timeline(chat));
    h.settle();
    // 初始帧可能已按默认贴底清掉未读；恢复计数后关闭聚焦，验证跳转本身不清未读。
    h.ctx.set_window_focused(false);
    h.app.0.room_mut().unread = 2;
    h.frame();
    assert!(h.find(Role::Label, "以下为未读消息").is_some());
    // 第 3 条不能并入已读段，同一人的第 4 条仍与它合并。
    let authors = h
        .all(Role::Label)
        .into_iter()
        .filter(|label| label.name() == Some("Ali"))
        .count();
    assert_eq!(authors, 2);
    assert_eq!(h.app.0.room().unread, 2);
    // 默认仍然贴底，最新一条直接可见。
    assert!(h.find(Role::Label, &message(4).text).is_some());

    h.click(Role::Button, "跳到首条未读");
    h.settle();
    assert_eq!(h.app.0.room().unread, 2);
    assert!(h.find(Role::Label, &message(3).text).is_some());
    assert!(h.find(Role::Button, "跳到首条未读").is_none());
    // 默认贴底没有被改变：最新一条仍在视口内。
    assert!(h.find(Role::Label, &message(4).text).is_some());
}
