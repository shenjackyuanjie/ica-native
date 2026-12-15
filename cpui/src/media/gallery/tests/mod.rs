use super::{Kind, collect_entries};
use crate::App;
use crate::ica::types::files::MessageFile;
use crate::model::{Chat, Message, Picture, Room};
use chrono::{Local, TimeZone};
use cpui::Shortcut;
use cpui_test::{Harness, Role, Setup};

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
