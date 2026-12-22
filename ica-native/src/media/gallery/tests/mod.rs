use super::{Kind, collect_entries};
use crate::App;
use crate::ica::types::files::MessageFile;
use crate::model::{Chat, Message, Picture, Room};
use chrono::{Local, TimeZone};
use cpui::Shortcut;
use cpui_test::{Harness, Role, Setup};

#[test]
fn offline_media_room_filters_real_demo_samples() {
    let chat = Chat::new(None);
    let room = chat
        .rooms
        .iter()
        .find(|r| r.name == "离线媒体样片")
        .unwrap();
    let entries = collect_entries(room, &[]);
    let first_month = entries.last().unwrap().month.clone();
    let latest_month = entries.first().unwrap().month.clone();
    let sticker = entries
        .iter()
        .find(|entry| entry.picture.as_ref().is_some_and(|pic| pic.sticker))
        .unwrap();
    let animation_month = sticker.month.clone();
    assert_ne!(first_month, latest_month);
    assert_ne!(animation_month, first_month);
    assert_ne!(animation_month, latest_month);
    assert!(
        room.messages
            .iter()
            .flat_map(|m| &m.downloads)
            .all(|file| file.url.is_empty())
    );

    let mut h = Harness::with(
        Setup::new().size(1060, 760),
        App {
            chat,
            ..Default::default()
        },
    );
    h.click(Role::Button, "离线媒体样片");
    h.shortcut(Shortcut::command('g').shift());
    h.settle();
    h.get(Role::Label, "共 14 项");
    assert!(h.find(Role::Button, "拉取更多图片").is_none());
    h.click(Role::RadioButton, "图片");
    h.click(Role::Button, &first_month);
    h.get(Role::Label, "共 1 项");
    h.click(Role::Button, &latest_month);
    h.get(Role::Label, "共 8 项");
    h.get(Role::Label, "[图片] 图片 #3");

    h.click(Role::Button, &animation_month);
    h.click(Role::RadioButton, "动图");
    h.get(Role::Label, "共 2 项");
    h.get(Role::Label, "[动图] 图片 #1");
    h.get(Role::Label, "[表情] 图片 #1");
    h.click(Role::RadioButton, "表情");
    h.get(Role::Label, "共 1 项");
    h.click(Role::Button, "定位原文");
    h.settle();
    assert!(!h.app.chat.gallery.open);
}

fn ts(year: i32, month: u32, day: u32) -> i64 {
    Local
        .with_ymd_and_hms(year, month, day, 12, 0, 0)
        .unwrap()
        .timestamp_millis()
}

#[test]
fn gallery_filters_categories_months_and_jumps_to_loaded_message() {
    let mut chat = Chat::connecting();
    let gif_bytes: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\xff\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
    let png_bytes = include_bytes!("../../../app/demo/city.png");
    chat.rooms.push(Room {
        id: 5,
        remote_id: -500,
        name: "摄影群".into(),
        group: true,
        messages: vec![
            Message {
                id: 1,
                remote_id: "m1".into(),
                timestamp_ms: ts(2026, 1, 15),
                author: "甲".into(),
                images: vec![Picture::local(png_bytes.to_vec())],
                ..Default::default()
            },
            Message {
                id: 2,
                remote_id: "m2".into(),
                timestamp_ms: ts(2026, 2, 10),
                author: "乙".into(),
                images: vec![Picture::local(gif_bytes.to_vec())],
                ..Default::default()
            },
            Message {
                id: 3,
                remote_id: "m3".into(),
                timestamp_ms: ts(2026, 2, 18),
                author: "丙".into(),
                downloads: vec![MessageFile {
                    file_type: "video/mp4".into(),
                    url: String::new(),
                    size: Some(1024),
                    name: Some("clip.mp4".into()),
                    fid: None,
                    ..Default::default()
                }],
                ..Default::default()
            },
            Message {
                id: 4,
                remote_id: "m4".into(),
                timestamp_ms: ts(2026, 2, 20),
                author: "丁".into(),
                downloads: vec![MessageFile {
                    file_type: "application/pdf".into(),
                    url: String::new(),
                    size: Some(2048),
                    name: Some("report.pdf".into()),
                    fid: None,
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    });

    let entries = collect_entries(&chat.rooms[0], &[]);
    assert_eq!(entries.len(), 4);
    assert_eq!(entries.iter().filter(|e| e.kind == Kind::Image).count(), 1);
    assert_eq!(
        entries.iter().filter(|e| e.kind == Kind::Animated).count(),
        1
    );
    assert_eq!(entries.iter().filter(|e| e.kind == Kind::Video).count(), 1);
    assert_eq!(entries.iter().filter(|e| e.kind == Kind::File).count(), 1);

    let mut h = Harness::with(
        Setup::new().size(980, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.shortcut(Shortcut::command('g').shift());
    h.settle();
    h.get(Role::Label, "共 4 项");

    h.click(Role::RadioButton, "表情");
    h.settle();
    h.get(Role::Label, "共 1 项");
    h.get(Role::Label, "[表情] 图片 #1");
    h.click(Role::RadioButton, "图片");
    h.settle();
    h.get(Role::Label, "共 1 项");
    h.get(Role::Label, "[图片] 图片 #1");
    h.click(Role::RadioButton, "视频");
    h.settle();
    h.get(Role::Label, "共 1 项");
    h.get(Role::Label, "[视频] clip.mp4");

    h.click(Role::Button, "定位原文");
    h.settle();
    assert!(!h.app.chat.gallery.open);
}

#[test]
fn remote_page_loads_automatic_slots_without_chat_history_and_uses_negotiated_cursor() {
    use crate::ica::{BridgeEvent, IcaCommand};
    use serde_json::json;
    use std::{sync::Arc, time::Duration};
    let (bridge, mut commands) = crate::bridge::Bridge::simulated(1);
    for (name, data) in [
        ("authSucceed", json!([{"historyCursor":true}])),
        ("onlineData", json!([{"uin":101,"online":true}])),
        (
            "setAllRooms",
            json!([[{"roomId":-7,"roomName":"测试","index":0,"unreadCount":0,"priority":3,"utime":1,"lastMessage":{}}]]),
        ),
    ] {
        bridge.inject(BridgeEvent::from_protocol("1", name, data));
    }
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    cpui::doctest::update(|ctrl| cpui::App::update(&mut app, ctrl));
    super::open(&mut app.chat, 0);
    let mut next = |chat: &mut Chat| {
        super::request_more(chat, 0);
        std::iter::from_fn(|| commands[0].try_recv().ok())
            .find_map(|cmd| match cmd {
                IcaCommand::SocketApiCallTracked {
                    event,
                    args,
                    request_id,
                    ..
                } if event == "fetchImageMessages" => Some((args[1].clone(), request_id)),
                _ => None,
            })
            .unwrap()
    };
    let (_, first) = next(&mut app.chat);
    let page = json!([[{"_id":"m","username":"甲","content":"","time":1000,"files":[
        {"type":"application/pdf","url":""},
        {"type":"image/png","url":"https://gchat.qpic.cn/download?fileid=demo"},
        {"type":"image/png","url":"https://example.org/public.png"},
        {"type":"image/png","url":"http://example.org/manual.png"}]},
        {},{"_id":7,"username":"乙","content":"","time":999,"deleted":1}]]);
    let ack = |chat: &mut Chat, id| {
        super::on_event(
            chat,
            101,
            &BridgeEvent::from_protocol(
                "1",
                "socketApiResponse",
                json!({"event":"fetchImageMessages","requestId":id,"ack":page}),
            ),
        );
    };
    ack(&mut app.chat, first);
    let (cursor, second) = next(&mut app.chat);
    assert_eq!(cursor, json!({"time":999,"id":7,"roomId":-7,"offset":3}));
    ack(&mut app.chat, first);
    assert_eq!(
        app.chat.gallery.pending.as_ref().unwrap().request_id,
        second
    );
    assert!(app.chat.room().messages.is_empty());
    app.chat.gallery.loader.stalled_timeout = Some(Duration::from_secs(60));
    let mut h = Harness::with(Setup::new().size(1000, 680), app);
    h.frame();
    h.get(Role::Button, "外链图片");
    let pending = &mut h.app.chat.gallery.loader.pending;
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].target.index, 0);
    assert_eq!(pending[1].target.index, 1);
    let (tx, rx) = tokio::sync::oneshot::channel();
    pending[0].result = rx;
    let bytes: Arc<[u8]> = Arc::from(include_bytes!("../../../app/demo/city.png").as_slice());
    assert!(
        tx.send(Ok(crate::media::LoadedImage::Inline(
            bytes,
            crate::media::Quality::Original
        )))
        .is_ok()
    );
    cpui::doctest::update(|ctrl| cpui::App::update(&mut h.app, ctrl));
    h.frame();
    h.click(Role::Button, "查看大图");
    let (_, window) = h.app.chat.viewer.latest().unwrap();
    assert_eq!(window.source, crate::media::viewer::Source::Gallery);
    assert!(window.opened.is_some());
    assert!(h.app.chat.room().messages.is_empty());
    h.app.chat.gallery.clear_remote();
    h.app
        .chat
        .bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol("1", "authSucceed", json!([])));
    cpui::doctest::update(|ctrl| cpui::App::update(&mut h.app, ctrl));
    let (_, legacy) = next(&mut h.app.chat);
    ack(&mut h.app.chat, legacy);
    assert_eq!(next(&mut h.app.chat).0, json!(3));
}
