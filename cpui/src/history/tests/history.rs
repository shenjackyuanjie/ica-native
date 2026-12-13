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
