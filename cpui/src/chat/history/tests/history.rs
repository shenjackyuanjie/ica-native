use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};

use crate::ica::types::files::MessageFile;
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

/// 演示数据里的长历史会话带着可继续翻页的保留区；截短后消息更少，但仍能按页补历史。
fn archive_chat() -> Chat {
    let mut rooms = crate::app::demo::rooms();
    let room = rooms
        .iter_mut()
        .find(|room| room.messages.len() >= 1000)
        .expect("演示数据包含长历史会话");
    let base = room.messages[0].id;
    room.messages = (0..200).map(|index| message(base + index)).collect();
    room.unread = 0;
    room.activity_ms = 0;
    room.read_through_ms = 0;
    room.has_older = true;
    let mut chat = Chat::connecting();
    chat.rooms = rooms;
    chat.selected = chat
        .rooms
        .iter()
        .position(|room| room.messages.len() == 200)
        .expect("截短的长历史会话仍在列表里");
    chat
}

/// 顶部一条可见且唯一的正文，用来确认补页后视口仍停在原处。
fn top_label(h: &Harness<Timeline>) -> (String, f32) {
    let labels: Vec<_> = h
        .all(Role::Label)
        .into_iter()
        .filter_map(|label| label.name().map(|name| (name.to_owned(), label.rect().y)))
        .collect();
    labels
        .iter()
        .filter(|(name, y)| {
            (44.0..260.0).contains(y)
                && labels.iter().filter(|(other, _)| other == name).count() == 1
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(name, y)| (name.clone(), *y))
        .expect("顶部有可见且唯一的正文")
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
        Picture::local(&include_bytes!("../../../app/demo/city.png")[..]),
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
    second.bytes = Some((&include_bytes!("../../../app/demo/summit.png")[..]).into());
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
    last.quote = Some("朋友：Earlier message".into());
    last.quote_author = Some("朋友".into());
    last.quote_id = Some("source".into());
    chat.rooms.push(Room {
        id: 1,
        messages,
        ..Default::default()
    });
    chat.room_mut().draft.text = "pending".into();
    let mut h = Harness::with(Setup::new().size(440, 480), Timeline(chat));
    assert!(h.find(Role::Label, "朋友：Earlier message").is_none());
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
        &include_bytes!("../../../app/demo/city.png")[..]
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

#[test]
fn preloading_older_follows_the_saved_setting_on_a_manual_scroll_to_the_top() {
    let mut h = Harness::with(Setup::new().size(460, 520), Timeline(archive_chat()));
    h.settle();
    let count = |h: &Harness<Timeline>| h.app.0.room().messages.len();
    let start = count(&h);
    // 首次进入停在底部，开关没开不会自己翻历史。
    assert!(h.find(Role::Button, "加载更早消息").is_none());

    // 关闭时滚到顶部只有按钮。
    h.scroll_at((240.0, 260.0), 0.0, -2_000_000.0);
    h.settle();
    assert_eq!(count(&h), start);
    assert!(h.find(Role::Button, "加载更早消息").is_some());
    h.click(Role::Button, "加载更早消息");
    h.settle();
    let after_button = count(&h);
    assert!(after_button > start);

    // 回到底部再回到顶部，记住补页前停在的那一行。
    h.scroll_at((240.0, 260.0), 0.0, 2_000_000.0);
    h.settle();
    h.scroll_at((240.0, 260.0), 0.0, -2_000_000.0);
    h.settle();
    let (anchor, at) = top_label(&h);

    // 已保存的开关打开后，用户向上滚到顶部自动补一页，并停在原来的行上。
    h.scroll_at((240.0, 260.0), 0.0, 400.0);
    h.settle();
    h.app.0.preferences.reading.optimize_method = crate::preferences::OptimizeMethod::Scroll;
    h.frame();
    assert_eq!(count(&h), after_button);
    h.scroll_at((240.0, 260.0), 0.0, -400.0);
    h.settle();
    let after_preload = count(&h);
    assert!(after_preload > after_button);
    let restored = h.get(Role::Label, &anchor).rect().y;
    assert!((restored - at).abs() <= 1.0, "补页后应停在原来的消息上");

    // 同一次滚动手势只补一页；布局变化也不会自己再翻历史。
    h.settle();
    assert_eq!(count(&h), after_preload);
    h.app.0.room_mut().messages[0].text = "brief\n".repeat(60);
    h.settle();
    assert_eq!(count(&h), after_preload);

    // 关闭策略：滚动不再自动补页，顶部也不提供加载入口。
    h.app.0.preferences.reading.optimize_method = crate::preferences::OptimizeMethod::None;
    h.scroll_at((240.0, 260.0), 0.0, 400.0);
    h.settle();
    h.scroll_at((240.0, 260.0), 0.0, -2_000_000.0);
    h.settle();
    assert_eq!(count(&h), after_preload);
    assert!(h.find(Role::Button, "加载更早消息").is_none());
}

#[test]
fn preloading_older_yields_to_programmatic_jumps_and_seeks() {
    let mut chat = archive_chat();
    chat.preferences.reading.optimize_method = crate::preferences::OptimizeMethod::Scroll;
    let mut h = Harness::with(Setup::new().size(460, 520), Timeline(chat));
    h.settle();
    let count = |h: &Harness<Timeline>| h.app.0.room().messages.len();
    let start = count(&h);

    // 程序跳到最早已加载的消息：列表停在顶部也不补页。
    let (room, first) = (h.app.0.room().id, h.app.0.room().messages[0].id);
    h.app.0.history.jump_to_message(room, first);
    h.settle();
    assert_eq!(count(&h), start);

    // 定位任务没结束时，用户滚到顶部也不补页，把加载让给逐页查找。
    h.scroll_at((240.0, 260.0), 0.0, 2_000_000.0);
    h.settle();
    let index = h.app.0.selected;
    crate::chat::lookup::jump_remote(&mut h.app.0, index, "missing".into());
    h.scroll_at((240.0, 260.0), 0.0, -2_000_000.0);
    h.settle();
    assert_eq!(count(&h), start);
}

#[test]
fn copying_a_message_never_overwrites_a_draft_in_edit_mode() {
    let mut chat = Chat::connecting();
    let mut target = message(2);
    target.text = "要复制的消息".into();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![message(1), target],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 480), Timeline(chat));
    // 正在编辑重发：草稿里是原消息正文，复制不能把它换成新内容。
    crate::chat::message_ops::begin_edit_room(h.app.0.room_mut(), 1);
    h.frame();
    let editing = h.app.0.room().draft.text.clone();
    assert!(h.app.0.room().draft.editing.is_some());
    h.secondary_click(Role::Label, "要复制的消息");
    h.click(Role::MenuItem, "复制到编辑区");
    let draft = &h.app.0.room().draft;
    assert_eq!(draft.text, editing);
    assert!(draft.editing.is_some());
}

#[test]
fn an_undownloaded_file_message_leaves_the_editor_alone() {
    let mut chat = Chat::connecting();
    let mut file_message = message(2);
    file_message.text.clear();
    file_message.downloads = vec![MessageFile {
        file_type: "file".into(),
        url: "https://c2cpicdw.qpic.cn/download/report".into(),
        size: Some(1024),
        name: Some("报告.pdf".into()),
        fid: None,
    }];
    chat.rooms.push(Room {
        id: 1,
        messages: vec![file_message],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 480), Timeline(chat));
    h.frame();
    h.secondary_click(Role::Label, "报告.pdf");
    h.click(Role::MenuItem, "复制到编辑区");
    // 文件没落盘：不进编辑区，也不动正文、引用与附件。
    let room = h.app.0.room();
    assert!(room.draft.text.is_empty());
    assert!(room.reply.is_none());
    assert!(room.draft.message_parts().pending_file.is_none());
}

#[test]
fn only_the_same_account_and_download_url_count_as_a_local_copy() {
    // 另一个账号的同名下载、以及同 URL 却没有会话内附件的任务，都不能当成本地副本。
    let url = "https://c2cpicdw.qpic.cn/download/report";
    assert!(super::actions::same_download(1, 1, Some(url), url));
    assert!(!super::actions::same_download(1, 2, Some(url), url));
    assert!(!super::actions::same_download(1, 1, None, url));
    assert!(!super::actions::same_download(1, 1, Some(url), ""));
    assert!(!super::actions::same_download(
        1,
        1,
        Some("https://c2cpicdw.qpic.cn/download/other"),
        url
    ));
}

#[test]
fn super_face_renders_as_large_face_and_disable_downgrades_to_plain_face() {
    let mut chat = Chat::connecting();
    let mut typed = message(70);
    typed.text = "看[QLottie: 13,114]".into();
    let mut face = message(71);
    face.text = "[QLottie: 13,114]".into();
    chat.rooms.push(Room {
        id: 12,
        messages: vec![typed, face],
        ..Default::default()
    });
    let name = crate::chat::composer::faces::name(114).expect("114 是内置表情");
    let detail = format!("超级表情 · {name} · 动画 13");
    let mut h = Harness::with(Setup::new().size(520, 620), Timeline(chat));
    // 默认开启：整串标记渲染成超级表情大图；句中夹带仍是可选择复制的原文。
    let big = h.get(Role::Image, &detail).rect();
    assert!(big.w >= 100.0 && big.h >= 100.0, "超级表情应显示为大图");
    h.get(Role::Label, "看[QLottie: 13,114]");
    // 关闭超级表情：不再有大图，同一条消息降级为普通 QQ 表情小图。
    h.app.0.preferences.reading.disable_super_face = true;
    h.frame();
    assert!(h.find(Role::Image, &detail).is_none());
    let small = h.get(Role::Image, name).rect();
    assert!(small.w < 100.0, "降级后应为普通表情尺寸");
}

#[test]
fn copying_a_super_face_to_the_editor_keeps_identity_but_a_typed_marker_stays_text() {
    let marker = "[QLottie: 1,311]";
    let build = |super_face: bool| {
        let mut chat = Chat::connecting();
        chat.rooms.push(Room {
            id: 13,
            messages: vec![Message {
                id: 1,
                sender_id: 10001,
                mine: true,
                author: "我".into(),
                text: marker.into(),
                super_face,
                ..Default::default()
            }],
            ..Default::default()
        });
        Harness::with(Setup::new().size(520, 480), Timeline(chat))
    };
    let name = crate::chat::composer::faces::name(311).expect("311 是内置表情");
    let detail = format!("超级表情 · {name} · 动画 1");
    // 面板选中后发出的超级表情：复制回编辑区仍是超级表情。
    let mut real = build(true);
    real.secondary_click(Role::Image, &detail);
    real.click(Role::MenuItem, "复制到编辑区");
    assert_eq!(real.app.0.room().draft.text, marker);
    assert!(
        real.app.0.room().draft.message_parts().super_face,
        "真实超级表情复制后保持身份"
    );
    // 手打的同形文字消息：即使显示层按协议整串识别，复制回编辑区也不升级成超级表情。
    let mut typed = build(false);
    typed.secondary_click(Role::Image, &detail);
    typed.click(Role::MenuItem, "复制到编辑区");
    assert_eq!(typed.app.0.room().draft.text, marker);
    assert!(
        !typed.app.0.room().draft.message_parts().super_face,
        "手打同形文本复制后仍是普通文字"
    );
}

fn video_message(id: u64, url: &str) -> Message {
    let mut video = message(id);
    video.text.clear();
    video.downloads = vec![MessageFile {
        file_type: "video/mp4".into(),
        url: url.into(),
        size: Some(2048),
        name: Some("clip.mp4".into()),
        fid: Some("fid-1".into()),
    }];
    video
}

#[test]
fn video_preview_is_default_and_system_player_failure_keeps_existing_cache() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![video_message(2, "")],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 480), Timeline(chat));
    h.frame();
    // 默认：点击视频只登记预览，不启动下载。
    h.click(Role::Button, "详情/播放");
    h.settle();
    let cached = h.app.0.transfers.video.clone().expect("默认应打开预览");
    assert!(h.app.0.transfers.jobs.is_empty());

    // 开启后：失败走原有警告，不产生任务，也不改写已有预览缓存。
    h.app.0.preferences.reading.system_video_player = true;
    h.frame();
    h.click(Role::Button, "详情/播放");
    h.settle();
    h.get(Role::Status, "离线演示附件没有远端地址");
    assert!(h.app.0.transfers.jobs.is_empty());
    let kept = h.app.0.transfers.video.as_ref().expect("旧缓存应原样保留");
    assert_eq!(kept.remote_msg_id, cached.remote_msg_id);
    assert_eq!(kept.file.name, cached.file.name);
    assert_eq!(kept.opening, cached.opening);
    // 没有旧缓存时也不会为系统播放器模式新建预览缓存。
    h.app.0.transfers.video = None;
    h.frame();
    h.click(Role::Button, "详情/播放");
    h.settle();
    assert!(h.app.0.transfers.video.is_none());
}

#[test]
fn system_player_preference_queues_the_existing_download_with_open_after() {
    let mut chat = connected_chat();
    let index = chat.selected;
    chat.rooms[index].messages.push(video_message(900, ""));
    chat.preferences.reading.system_video_player = true;
    let mut h = Harness::with(Setup::new().size(720, 620), Timeline(chat));
    h.frame();
    h.click(Role::Button, "详情/播放");
    // 已连接夹具持续请求重绘，不等待稳定，只需再走一帧让动作结算。
    h.frame();
    assert!(h.app.0.transfers.video.is_none(), "不再先弹预览");
    let job = h.app.0.transfers.jobs.first().expect("应进入已有下载队列");
    assert_eq!(job.file_name, "clip.mp4");
    assert!(job.open_after, "下载完成后交给系统默认播放器打开");
}
