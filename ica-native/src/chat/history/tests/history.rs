use cpui::{App, Key, Ui};
use cpui_test::{Harness, Role, Setup};

use crate::ica::types::files::MessageFile;
use crate::model::{Chat, Message, Picture, Room};
use crate::preferences::Density;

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

#[test]
fn card_cover_uses_only_official_feed_metadata_and_keeps_attachments_separate() {
    let mut m = message(1);
    let archive = "http://qungz.photo.store.qq.com/example/photo/cover/640?token=demo";
    let example = |cover| serde_json::json!({ "meta": { "feed": { "cover": cover } } });
    let cover = |m: &Message| super::card::feed_cover_target(m).map(|url| url.to_string());
    m.code = Some(example(archive));
    assert_eq!(cover(&m), Some(archive.replacen("http:", "https:", 1)));
    let channel = "https://channel.qpic.cn/example/cover/640";
    m.code = Some(serde_json::Value::String(example(channel).to_string()));
    assert_eq!(cover(&m).as_deref(), Some(channel));
    m.images.push(Picture::default());
    assert!(cover(&m).is_none());
    m.images.clear();
    m.visibility.deleted = true;
    assert!(cover(&m).is_none());
    m.visibility.deleted = false;
    m.code = Some(example("https://channel.qpic.cn.invalid/cover.png"));
    assert!(cover(&m).is_none());
    m.code = Some(serde_json::json!({ "meta": { "news": { "cover": channel } } }));
    assert!(cover(&m).is_none());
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
fn clicking_a_quote_keeps_the_reply_draft_and_reveals_the_local_source() {
    let mut messages: Vec<_> = (1..90).map(message).collect();
    messages[0].remote_id = "source".into();
    let last = messages.last_mut().unwrap();
    last.quote = Some("朋友：Earlier message".into());
    last.quote_author = Some("朋友".into());
    last.quote_id = Some("source".into());
    for density in [
        Density::Comfortable,
        Density::Compact,
        Density::Plain,
        Density::Qq2008,
    ] {
        let mut chat = Chat::connecting();
        chat.preferences.reading.density = density;
        chat.rooms.push(Room {
            id: 1,
            messages: messages.clone(),
            ..Default::default()
        });
        chat.room_mut().draft.text = "pending".into();
        let mut h = Harness::with(Setup::new().size(440, 480), Timeline(chat));
        if density == Density::Qq2008 {
            let label = "↳ 朋友：Earlier message";
            h.get(Role::Link, label);
            let mut focused = false;
            for _ in 0..32 {
                h.key(Key::Tab);
                if h.focused()
                    .and_then(|e| e.name().map(str::to_owned))
                    .as_deref()
                    == Some(label)
                {
                    focused = true;
                    break;
                }
            }
            assert!(focused, "按 Tab 可聚焦引用行");
            h.key(Key::Enter);
        } else if density == Density::Plain {
            h.click(Role::Link, "↳ 朋友：Earlier message");
        } else {
            h.click(Role::Label, "Earlier message");
        }
        h.settle();
        assert!(
            h.get(Role::Label, &message(1).text).rect().y < 240.0,
            "{density:?}"
        );
        assert_eq!(h.app.0.room().draft.text, "pending");
    }
}

#[test]
fn unavailable_quote_stays_in_the_current_room_despite_a_matching_id_elsewhere() {
    let mut chat = Chat::connecting();
    chat.preferences.reading.density = Density::Plain;
    let mut reply = message(2);
    set_quote(&mut reply, "朋友", "源消息不在当前会话");
    chat.rooms = vec![
        Room {
            id: 1,
            account: 1,
            messages: vec![reply],
            ..Default::default()
        },
        Room {
            id: 2,
            account: 2,
            messages: vec![Message {
                remote_id: "source".into(),
                ..message(1)
            }],
            ..Default::default()
        },
    ];
    let mut h = Harness::with(Setup::new().size(440, 480), Timeline(chat));
    h.click(Role::Link, "↳ 朋友：源消息不在当前会话");
    assert_eq!(h.app.0.room().id, 1);
    assert!(
        h.app.0.room().lookup.seeking(),
        "沿用当前会话的缺失定位流程"
    );
    assert!(!h.app.0.rooms[1].lookup.seeking());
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
fn media_follows_utf16_offsets_without_splitting_emoji_or_renumbering_slots() {
    let mut chat = Chat::connecting();
    let mut msg = message(1);
    msg.text = "前😀后".into();
    msg.images = vec![
        Picture {
            error: Some("尾图"),
            ..Default::default()
        },
        Picture {
            sticker: true,
            error: Some("表情"),
            ..Default::default()
        },
    ];
    msg.reply_files = [4, 3]
        .map(|order| MessageFile {
            order: Some(order),
            ..Default::default()
        })
        .into();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![msg],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 800), Timeline(chat));
    let y = |label: &str| h.get(Role::Label, label).rect().y;
    assert!(y("前😀") < y("表情") && y("表情") < y("后") && y("后") < y("尾图"));
    // 指向代理对中间必须整条回退，不能吞字或截断。
    h.app.0.room_mut().messages[0].reply_files[1].order = Some(2);
    h.frame();
    assert!(h.get(Role::Label, "尾图").rect().y < h.get(Role::Label, "前😀后").rect().y);
}

#[test]
fn only_a_standalone_emoji_message_uses_the_large_display() {
    let mut chat = Chat::connecting();
    let mut solo = message(1);
    solo.text = "😀".into();
    let mut mixed = message(2);
    mixed.text = "😃".into();
    mixed.images.push(Picture {
        error: Some("图文混排图片"),
        ..Default::default()
    });
    mixed.reply_files.push(MessageFile {
        order: Some(0),
        ..Default::default()
    });
    chat.rooms.push(Room {
        id: 1,
        messages: vec![solo, mixed],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(440, 580), Timeline(chat));
    h.settle();
    let solo = h.get(Role::Label, "😀").rect();
    let mixed = h.get(Role::Label, "😃").rect();
    assert!(
        solo.h > mixed.h,
        "只有单独发送的表情应放大：{solo:?} 对比 {mixed:?}"
    );
}

#[test]
fn mixed_aspect_message_images_keep_their_slots_without_clickable_letterboxing() {
    let picture = |width, height, rgb| {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb(rgb));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        Picture::local(png.into_inner())
    };
    let mut chat = Chat::connecting();
    let mut msg = message(1);
    msg.images = vec![
        picture(280, 50, [210, 41, 60]),
        picture(46, 280, [41, 170, 71]),
        picture(110, 100, [37, 95, 220]),
    ];
    assert!(msg.images.iter().all(|pic| !pic.sticker));
    chat.rooms.push(Room {
        id: 1,
        messages: vec![msg],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(760, 640), Timeline(chat));
    let rect =
        |h: &Harness<Timeline>, slot| h.get(Role::Image, &format!("消息图片 {slot}/3")).rect();
    let wide = rect(&h, 1);
    let tall = rect(&h, 2);
    let square = rect(&h, 3);
    assert!(wide.x < tall.x && tall.x < square.x);
    assert!((wide.w / wide.h - 5.6).abs() < 0.15);
    assert!((tall.h / tall.w - 280.0 / 46.0).abs() < 0.3);
    assert!((square.w / square.h - 1.1).abs() < 0.06);

    // 窄窗仍由格线换行；点击竖图原先两侧的多余区域不打开图片。
    h.resize(320, 640);
    let wide = rect(&h, 1);
    let tall = rect(&h, 2);
    let square = rect(&h, 3);
    assert!(wide.x < tall.x && square.y > tall.y + tall.h);
    h.click_at((tall.x + tall.w + 8.0, tall.y + tall.h / 2.0));
    assert!(h.app.0.viewer.latest().is_none());
    h.click(Role::Image, "消息图片 2/3");
    assert_eq!(
        h.app
            .0
            .viewer
            .latest()
            .unwrap()
            .1
            .opened
            .as_ref()
            .unwrap()
            .slot,
        1
    );
}

#[test]
fn recalled_message_keeps_sender_and_shows_recall_details() {
    let mut chat = Chat::connecting();
    let mut recalled = message(1);
    recalled.remote_id = "recalled-1".into();
    recalled.author = "吃♡".into();
    recalled.avatar = "吃".into();
    recalled.text = "仍然可读的回复正文".into();
    recalled.quote = Some("甲：原引用".into());
    recalled.quote_author = Some("甲".into());
    recalled.mark_recalled(Some(crate::ica::types::message::RecallInfo {
        time: Some(1_797_315_276_660),
        operator: "吃♡(1366348913)".into(),
    }));
    chat.rooms.push(Room {
        id: 1,
        remote_id: -7,
        group: true,
        messages: vec![recalled],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 480), Timeline(chat));
    assert!(
        h.find(Role::Label, "吃♡").is_some(),
        "撤回后仍保留发送者身份"
    );
    let labels: Vec<_> = h
        .all(Role::Label)
        .into_iter()
        .filter_map(|label| label.name().map(str::to_owned))
        .collect();
    assert!(
        labels.iter().any(|label| {
            label.starts_with("消息于 ") && label.contains("被 吃♡(1366348913) 撤回")
        }),
        "撤回气泡应显示撤回时间与操作者: {labels:?}"
    );
    assert!(h.find(Role::Label, "仍然可读的回复正文").is_none());
    assert!(h.find(Role::Label, "已撤回 · 已手动显示").is_none());
    assert!(h.app.0.room_mut().messages[0].show_recalled());
    h.settle();
    h.get(Role::Label, "已撤回 · 已手动显示");
    h.get(Role::Label, "原引用");
    h.get(Role::Label, "仍然可读的回复正文");
    h.app.0.preferences.reading.density = crate::preferences::Density::Plain;
    h.settle();
    h.get(Role::Label, "已撤回 · 已手动显示");
    h.get(Role::Label, "仍然可读的回复正文");
}

#[test]
fn group_admin_menu_can_recall_another_members_message() {
    let mut chat = Chat::connecting();
    let mut mine = message(1);
    mine.mine = true;
    mine.sender_id = 10001;
    mine.author = "我".into();
    mine.remote_id = "mine-1".into();
    let mut other = message(2);
    other.sender_id = 20002;
    other.author = "群友".into();
    other.remote_id = "other-2".into();
    chat.rooms.push(Room {
        id: 1,
        remote_id: -7,
        group: true,
        messages: vec![mine, other.clone()],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 480), Timeline(chat));
    crate::directory::load_members(&mut h.app.0, 0, false).unwrap();
    h.frame();
    h.secondary_click(Role::Label, &other.text);
    assert!(h.find(Role::MenuItem, "撤回消息").is_some());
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
fn oversized_chat_image_shows_size_and_only_allows_an_explicit_force_preview() {
    let mut chat = connected_chat();
    let remote = crate::media::Remote::parse("https://gchat.qpic.cn/download?fileid=demo").unwrap();
    chat.preferences.config_lang = Some("en".into());
    chat.preferences.reading.chat_image_limit_mib = 8;
    chat.rooms[chat.selected].messages = vec![Message {
        images: vec![Picture {
            remote: Some(remote),
            image_limit: Some(crate::media::ChatImageLimit::Configured(8 << 20)),
            original_size: Some(48 << 20),
            ..Default::default()
        }],
        ..message(1)
    }];
    let mut h = Harness::with(Setup::new().size(420, 460), Timeline(chat));
    h.settle();
    assert!(
        h.find(
            Role::Label,
            "Image exceeds the download limit. Adjust it in Preferences → Storage."
        )
        .is_some()
    );
    assert!(h.find(Role::Button, "重试加载").is_none());
    assert!(h.find(Role::Button, "Load with new limit").is_none());
    assert!(h.find(Role::Label, "Original file: 48.0 MiB").is_some());
    assert!(h.find(Role::Button, "Preview anyway").is_some());
    assert!(!h.app.0.room().messages[0].images[0].loading);

    let pic = &mut h.app.0.room_mut().messages[0].images[0];
    pic.image_limit = Some(crate::media::ChatImageLimit::DecodeBudget);
    pic.original_size = Some(6_793_320);
    h.app.0.preferences.reading.chat_image_limit_mib = 1024;
    h.settle();
    assert!(
        h.find(
            Role::Label,
            "Image dimensions or decoding memory exceed the standard preview limit."
        )
        .is_some()
    );
    assert!(h.find(Role::Label, "Original file: 6.5 MiB").is_some());
    assert!(h.find(Role::Button, "Preview anyway").is_some());
    assert!(h.find(Role::Button, "Load with new limit").is_none());
    let pic = &mut h.app.0.room_mut().messages[0].images[0];
    pic.external = Some("https://example.invalid/image.png".into());
    h.frame();
    assert!(h.find(Role::Button, "Save original as…").is_none());
    assert!(h.find(Role::Button, "Preview anyway").is_none());
    h.app.0.room_mut().messages[0].images[0].external = None;
    h.frame();
    assert!(
        h.click(Role::Button, "Save original as…")
            .file_dialog
            .is_some()
    );

    h.app.0.room_mut().messages[0].images[0].image_limit =
        Some(crate::media::ChatImageLimit::Configured(8 << 20));
    h.settle();
    assert!(!h.app.0.room().messages[0].images[0].loading);
    h.click(Role::Button, "Load with new limit");
    assert!(h.app.0.room().messages[0].images[0].loading);
}

#[test]
fn preloading_older_follows_wheel_glide_without_repeating() {
    let mut h = Harness::with(
        Setup::new().size(460, 520).motion(true),
        Timeline(archive_chat()),
    );
    h.settle();
    let count = |h: &Harness<Timeline>| h.app.0.room().messages.len();
    let start = count(&h);
    // 首次进入停在底部，不自动翻历史。
    assert_eq!(count(&h), start);
    assert!(h.find(Role::Button, "加载更早消息").is_none());

    // 程序跳到首条不应补页。由此向下离开预取范围，再滚一格回到附近。
    let room_id = h.app.0.room().id;
    let first = h.app.0.room().messages[0].id;
    h.app.0.history.jump_to_message(room_id, first);
    h.settle();
    assert_eq!(count(&h), start);
    h.get(Role::Button, "加载更早消息");
    h.scroll_at((240.0, 260.0), 0.0, 620.0);
    h.settle();
    h.ctx.input.scroll_notches = true;
    h.scroll_at((240.0, 260.0), 0.0, -330.0);
    assert_eq!(count(&h), start, "滚轮输入帧尚未缓动到预取区");
    h.settle();
    let after_scroll = count(&h);
    assert!(after_scroll > start, "缓动跨入预取区后应加载，不必再滚一次");

    // 同一次滚动只补一页；静置或布局变化不会继续翻历史。
    h.settle();
    assert_eq!(count(&h), after_scroll);
    h.app.0.room_mut().messages[0].text = "brief\n".repeat(60);
    h.settle();
    assert_eq!(count(&h), after_scroll);

    // 定位任务在途时，即使滚到顶部也不抢占补页。
    h.scroll_at((240.0, 260.0), 0.0, 2_000_000.0);
    h.settle();
    let index = h.app.0.selected;
    crate::chat::lookup::jump_remote(&mut h.app.0, index, "missing".into());
    h.scroll_at((240.0, 260.0), 0.0, -2_000_000.0);
    h.settle();
    assert_eq!(count(&h), after_scroll, "定位任务在途时不抢占补页");
}

#[test]
fn preloading_older_accepts_top_scroll_and_keeps_the_manual_button() {
    let mut h = Harness::with(Setup::new().size(460, 520), Timeline(archive_chat()));
    let go_to_top = |h: &mut Harness<Timeline>| {
        let room = h.app.0.room();
        let (room_id, first) = (room.id, room.messages[0].id);
        h.app.0.history.jump_to_message(room_id, first);
        h.settle();
    };
    go_to_top(&mut h);
    let before = h.app.0.room().messages.len();
    let text = h.app.0.room().messages[0].text.clone();
    let y = h.get(Role::Label, &text).rect().y;
    h.secondary_click(Role::Label, &text);
    let menu = h.get(Role::MenuItem, "复制文本").center();
    h.scroll_at(menu, 0.0, -40.0);
    h.settle();
    assert_eq!(h.app.0.room().messages.len(), before, "菜单滚轮不穿透");
    h.key(cpui::Key::Escape);
    h.settle();
    h.app.0.room_mut().loading = true;
    h.frame();
    let busy = h.get(Role::Button, "正在加载更早消息…").center();
    h.click_at(busy);
    h.scroll_at((240.0, 260.0), 0.0, -40.0);
    assert_eq!(h.app.0.room().messages.len(), before);

    h.app.0.room_mut().loading = false;
    h.frame();
    h.scroll_at((240.0, 260.0), 0.0, -40.0);
    h.settle();
    let after = h.app.0.room().messages.len();
    assert!(after > before, "已贴顶再上滚时也能加载");
    assert!((h.get(Role::Label, &text).rect().y - y).abs() <= 1.0);

    go_to_top(&mut h);
    h.click(Role::Button, "加载更早消息");
    h.settle();
    assert_eq!(
        h.app.0.room().messages.len() - after,
        after - before,
        "手动也恰好加载一页"
    );

    // 关闭策略时保持仅显示已加载消息。
    let mut off = Harness::with(Setup::new().size(460, 520), Timeline(archive_chat()));
    off.app.0.preferences.reading.optimize_method = crate::preferences::OptimizeMethod::None;
    go_to_top(&mut off);
    let before = off.app.0.room().messages.len();
    off.scroll_at((240.0, 260.0), 0.0, -40.0);
    off.settle();
    assert_eq!(off.app.0.room().messages.len(), before);
    assert!(off.find(Role::Button, "加载更早消息").is_none());
}

#[test]
fn edit_menu_does_not_replace_an_existing_draft_with_another_message() {
    let mut chat = Chat::connecting();
    let mut source = message(1);
    source.mine = true;
    source.text = "要编辑的原消息".into();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![source],
        ..Default::default()
    });
    let image = Picture::local(&include_bytes!("../../../app/demo/city.png")[..]);
    assert!(
        chat.room_mut()
            .draft
            .restore("现有草稿".into(), vec![image])
    );
    let mut h = Harness::with(Setup::new().size(520, 480), Timeline(chat));
    h.secondary_click(Role::Label, "要编辑的原消息");
    h.click(Role::MenuItem, "编辑重发");
    let draft = &h.app.0.room().draft;
    assert_eq!(draft.text, "现有草稿");
    assert_eq!(draft.message_parts().images.len(), 1);
    assert!(draft.editing.is_none());
}

#[test]
fn copying_a_message_never_overwrites_a_draft_in_edit_mode() {
    let mut chat = Chat::connecting();
    let mut target = message(2);
    target.text = "要复制的消息".into();
    let mut source = message(1);
    source.mine = true;
    chat.rooms.push(Room {
        id: 1,
        messages: vec![source, target],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 480), Timeline(chat));
    // 正在编辑重发：草稿里是原消息正文，复制不能把它换成新内容。
    crate::chat::message_ops::begin_edit_room(h.app.0.room_mut(), 1, false).unwrap();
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
        ..Default::default()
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

    // 本地副本只认同账号且同 URL 的下载，其他账号或缺少附件身份都不能复用。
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

fn video_message(id: u64, url: &str) -> Message {
    let mut video = message(id);
    video.text.clear();
    video.downloads = vec![MessageFile {
        file_type: "video/mp4".into(),
        url: url.into(),
        size: Some(2048),
        name: Some("clip.mp4".into()),
        fid: Some("fid-1".into()),
        ..Default::default()
    }];
    video
}

#[test]
fn video_browser_button_requires_a_visible_video_with_a_web_link() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![video_message(
            2,
            "https://example.invalid/clip.mp4?token=a%2Bb",
        )],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 480), Timeline(chat));
    h.frame();
    h.get(Role::Button, "浏览器播放");
    h.get(Role::Button, "详情/播放");
    h.get(Role::Button, "下载");
    assert!(h.app.0.transfers.jobs.is_empty());

    h.app.0.room_mut().messages[0].downloads[0].url = "file:///clip.mp4".into();
    h.frame();
    assert!(h.find(Role::Button, "浏览器播放").is_none());
    h.get(Role::Button, "详情/播放");

    h.app.0.room_mut().messages[0].downloads[0].url = "https://example.invalid/clip.mp4".into();
    h.app.0.preferences.reading.hide_videos = true;
    h.frame();
    assert!(h.find(Role::Button, "浏览器播放").is_none());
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

const LONG_QUOTED_AUTHOR: &str = "LongQuotedSenderNameWithoutSpaces";
const LONG_QUOTED_BODY: &str = "Narrow window mixed 中文 alongside VeryLongUnbreakableEnglishToken0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ.";
const SHORT_QUOTED_BODY: &str = "今天下午一起把设计稿过一遍，重点看回复引用块。";

fn set_quote(message: &mut Message, author: &str, body: &str) {
    message.author = "演示发言人".into();
    message.avatar = "演".into();
    message.sender_id = 20001;
    message.remote_id = "reply-1".into();
    message.text = "这是我对上面那条消息的回复正文。".into();
    message.quote_author = Some(author.into());
    message.quote = Some(format!("{author}：{body}"));
    message.quote_id = Some("source".into());
}

fn quote_picture(rgb: [u8; 3]) -> Picture {
    let image = image::RgbImage::from_pixel(160, 80, image::Rgb(rgb));
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    Picture::local(png.into_inner())
}

#[test]
fn plain_history_draws_allowed_photos_and_keeps_explicit_hide_and_manual_loading() {
    let mut chat = connected_chat();
    chat.preferences.reading.density = Density::Plain;
    chat.preferences.reading.manual_images = true;
    let mut source = message(1);
    source.remote_id = "source".into();
    source.mine = true;
    source.text.clear();
    source.images = vec![quote_picture([41, 113, 223])];
    let mut reply = message(2);
    set_quote(&mut reply, "图像作者", "[图片或附件]");
    reply.images = vec![Picture {
        remote: Some(
            crate::media::Remote::parse(
                "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=demo&rkey=old",
            )
            .unwrap(),
        ),
        ..Default::default()
    }];
    chat.room_mut().messages = vec![source, reply];
    let mut h = Harness::with(Setup::new().size(300, 600), Timeline(chat));
    let picture = h.get(Role::Image, "消息图片").rect();
    assert!(picture.x >= 0.0 && picture.x + picture.w < 300.0);
    assert!((picture.w / picture.h - 2.0).abs() < 0.05);
    assert!(solid_extent(h.snapshot(), 0x2971df, 10).is_some());
    h.get(Role::Image, "引用图片");
    h.get(Role::Button, "加载图片");
    assert!(!h.app.0.room().messages[1].images[0].loading);
    assert!(h.find(Role::Label, "[图片 × 1]").is_none());

    h.app.0.preferences.hide_images = true;
    h.app.0.preferences.reading.manual_images = false;
    h.frame();
    assert!(h.find(Role::Image, "消息图片").is_none());
    assert!(h.find(Role::Image, "引用图片").is_none());
    assert!(solid_extent(h.snapshot(), 0x2971df, 10).is_none());
    assert!(h.find(Role::Button, "加载图片").is_none());
    assert!(!h.app.0.room().messages[1].images[0].loading);
}

#[test]
fn multi_image_menu_routes_each_picture_including_preview_only_tiles() {
    let mut chat = Chat::connecting();
    chat.preferences.reading.manual_images = true;
    let mut msg = message(1);
    msg.text = "带两张图的消息".into();
    msg.images = vec![
        quote_picture([41, 113, 223]),
        Picture {
            preview: quote_picture([223, 113, 41]).bytes,
            remote: crate::media::Remote::parse(
                "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=menu-fixture",
            ),
            ..Default::default()
        },
    ];
    chat.rooms.push(Room {
        id: 1,
        messages: vec![msg],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(850, 640), Timeline(chat));

    // 点中第二张图片，菜单应直接操作已显示的预览，且仍有单独的原图保存入口。
    h.secondary_click(Role::Image, "消息图片 2/2");
    h.get(Role::MenuItem, "另存原图");
    let copied = h.click(Role::MenuItem, "复制图片预览");
    let bytes = copied.clipboard_image.expect("应复制第二张图片的预览");
    let bitmap = cpui::Bitmap::from_png(bytes.png()).unwrap();
    assert_eq!(&bitmap.rgba()[..3], &[223, 113, 41]);

    // 从消息文本打开时，两张图片都必须能通过编号子菜单访问。
    h.settle();
    h.secondary_click(Role::Label, "带两张图的消息");
    h.get(Role::MenuItem, "图片 1");
    h.get(Role::MenuItem, "图片 2");
    h.hover(Role::MenuItem, "图片 1");
    h.settle();
    let copied = h.click(Role::MenuItem, "复制图片");
    let bytes = copied.clipboard_image.expect("应复制第一张原图");
    let bitmap = cpui::Bitmap::from_png(bytes.png()).unwrap();
    assert_eq!(&bitmap.rgba()[..3], &[41, 113, 223]);

    h.app.0.room_mut().messages[0].images.truncate(1);
    h.settle();
    h.secondary_click(Role::Image, "消息图片");
    h.get(Role::MenuItem, "复制图片");
    assert!(h.find(Role::MenuItem, "图片 1").is_none());
}

#[test]
fn plain_multiselect_keeps_own_photos_readable_at_minimum_width() {
    let mut chat = Chat::connecting();
    chat.preferences.reading.density = Density::Plain;
    let mut own = message(1);
    own.mine = true;
    own.author = "演示中名字较长的发送者".into();
    own.text.clear();
    own.images = vec![quote_picture([41, 113, 223]), quote_picture([223, 113, 41])];
    chat.rooms.push(Room {
        id: 1,
        messages: vec![own],
        ..Default::default()
    });
    // 380 px 主窗保留 68 px 会话分组栏，聊天区只剩 312 px。
    let mut h = Harness::with(Setup::new().size(312, 640), Timeline(chat));
    h.secondary_click(Role::Image, "消息图片 1/2");
    h.click(Role::MenuItem, "多选");
    h.settle();
    assert!(h.app.0.room().selection.selected(1));
    for slot in [1, 2] {
        let rect = h.get(Role::Image, &format!("消息图片 {slot}/2")).rect();
        assert!(
            rect.w >= 64.0 && rect.h >= 32.0 && rect.x >= 0.0 && rect.x + rect.w <= 312.0,
            "{rect:?}"
        );
    }
}

#[test]
fn quote_snapshot_faces_flow_with_small_text_and_keep_the_source_jump() {
    let mut chat = connected_chat();
    let mut messages: Vec<_> = (1..90).map(message).collect();
    let reply = messages.last_mut().unwrap();
    reply.text = "收到".into();
    crate::bridge::messages::apply_quote(
        reply,
        Some(crate::ica::types::message::ReplyMessage {
            msg_id: "source".into(),
            content: "前[Face: 178]后[Face: 0][Face: 65535]".into(),
            file: None,
            files: Vec::new(),
            sender_name: "甲".into(),
        }),
        chat.room().remote_id,
        &Default::default(),
    );
    chat.room_mut().messages = messages;
    let mut h = Harness::with(Setup::new().size(520, 360), Timeline(chat));
    let first = h.get(Role::Image, "斜眼笑").rect();
    let second = h.get(Role::Image, "惊讶").rect();
    let before = h.get(Role::Label, "前").rect();
    let after = h.get(Role::Label, "后").rect();
    assert!(before.x < first.x && first.x < after.x && after.x < second.x);
    assert!(
        (first.h - before.h).abs() <= 1.0 && (first.y - after.y).abs() <= 1.0,
        "{first:?} {before:?} {after:?}"
    );
    assert!((first.h - second.h).abs() <= 1.0 && first.h < 20.0);
    h.get(Role::Label, "[QQ 表情]");
    assert!(
        h.get(Role::Label, "甲").rect().w < 200.0,
        "短引用应按内容收缩"
    );
    assert!(
        h.all(Role::Label)
            .iter()
            .all(|l| !l.name().is_some_and(|s| s.contains("[Face: ")))
    );
    h.shortcut(cpui::Shortcut::command('=').shift());
    h.settle();
    let enlarged = h.get(Role::Image, "斜眼笑").rect();
    let label = h.get(Role::Label, "前").rect();
    assert!(
        enlarged.h > first.h && (enlarged.h - label.h).abs() <= 1.0,
        "{enlarged:?} {label:?}"
    );
    let room = h.app.0.room_mut();
    room.messages[0].remote_id = "source".into();
    room.messages.last_mut().unwrap().quote = Some(format!("甲：{}", "[Face: 178]".repeat(80)));
    h.resize(300, 360);
    h.settle();
    let faces: Vec<_> = h
        .all(Role::Image)
        .into_iter()
        .filter(|i| i.name() == Some("斜眼笑"))
        .collect();
    let head = faces[0].rect();
    let tail = faces.last().unwrap().rect();
    assert!(tail.y > head.y && tail.y - head.y <= head.h + 1.0);
    assert!(tail.x + tail.w < 300.0);
    h.get(Role::Label, "…");
    let target = faces[0].center();
    h.click_at(target);
    h.settle();
    assert!(h.get(Role::Label, &message(1).text).rect().y < 240.0);
}

#[test]
fn quote_photo_reuses_one_original_slot_without_stealing_the_quote_jump() {
    let mut chat = connected_chat();
    let remote = crate::media::Remote::parse(
        "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=demo&rkey=old",
    )
    .unwrap();
    let mut messages: Vec<_> = (1..90).map(message).collect();
    let source = &mut messages[0];
    source.remote_id = "source".into();
    source.time = "06:27".into();
    source.text.clear();
    let external = "https://example.invalid/quote.png";
    source.images = vec![
        Picture::local(&b"invalid image"[..]),
        Picture {
            external: Some(external.into()),
            remote: crate::media::Remote::parse_external(external),
            ..Default::default()
        },
        Picture {
            remote: Some(remote.clone()),
            ..Default::default()
        },
        Picture {
            remote: Some(remote),
            ..Default::default()
        },
    ];
    crate::bridge::messages::apply_quote(
        messages.last_mut().unwrap(),
        Some(crate::ica::types::message::ReplyMessage {
            msg_id: "source".into(),
            content: String::new(),
            file: None,
            files: vec![MessageFile {
                file_type: "image/png".into(),
                ..Default::default()
            }],
            sender_name: "被引用作者".into(),
        }),
        chat.room().remote_id,
        &Default::default(),
    );
    chat.room_mut().messages = messages;
    chat.room_mut().draft.text = "未发草稿".into();
    chat.preferences.reading.manual_images = true;
    let mut h = Harness::with(Setup::new().size(300, 360), Timeline(chat));
    h.get(Role::Label, "[图片或附件]");
    assert!(!h.app.0.room().messages[0].images[2].loading);
    assert!(h.find(Role::Label, "06:27").is_none());

    // 原消息不在视口；首个可请求槽位使用离线测试传输，失败不重试也不拉后续槽。
    h.app.0.preferences.reading.manual_images = false;
    h.frame();
    assert!(h.app.0.room().messages[0].images[2].loading);
    for _ in 0..200 {
        pump(&mut h.app.0);
        if h.app.0.room().messages[0].images[2].error.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.frame();
    let pictures = &h.app.0.room().messages[0].images;
    assert!(!pictures[1].loading, "引用不得再次发起手动外链请求");
    assert!(pictures[2].error.is_some());
    assert!(!pictures[3].loading && pictures[3].error.is_none());
    h.get(Role::Label, "[图片或附件]");

    // 模拟原消息成功加载图片；返回引用时直接用同一槽位已有的缓存。
    h.app.0.room_mut().messages[0].images[2..]
        .clone_from_slice(&[quote_picture([41, 113, 223]), quote_picture([31, 173, 83])]);
    h.app.0.room_mut().messages.last_mut().unwrap().text =
        "这是一条足够长的回复，用来确认引用图片随气泡宽度缩放，不随窗口固定到同一尺寸。".into();
    h.frame();
    let thumbnail = h.get(Role::Image, "引用图片").rect();
    assert!(thumbnail.w > 0.0 && thumbnail.h <= 69.0);
    assert!((thumbnail.w / thumbnail.h - 2.0).abs() < 0.05);
    h.resize(720, 360);
    h.settle();
    let wide = h.get(Role::Image, "引用图片").rect();
    assert!(
        wide.w > thumbnail.w && wide.h <= 69.0,
        "窄窗 {thumbnail:?}，宽窗 {wide:?}"
    );
    assert!((wide.w / wide.h - 2.0).abs() < 0.05);
    h.resize(300, 360);
    h.settle();
    assert!(solid_extent(h.snapshot(), 0x2971df, 10).is_some());
    assert!(solid_extent(h.snapshot(), 0x1fad53, 10).is_none());
    assert!(h.find(Role::Label, "[图片或附件]").is_none());

    h.app.0.preferences.hide_images = true;
    h.frame();
    assert!(h.find(Role::Image, "引用图片").is_none());
    h.get(Role::Label, "[图片或附件]");
    h.app.0.preferences.hide_images = false;
    h.frame();
    let frame = h.click(Role::Image, "引用图片");
    let (window, image) = h.app.0.viewer.latest().unwrap();
    assert!(
        frame
            .open_windows
            .iter()
            .any(|(opened, _)| *opened == window)
    );
    let opened = image.opened.as_ref().unwrap();
    assert_eq!(
        (opened.origin.account, opened.origin.message, opened.slot),
        (1, 1, 2)
    );
    assert_eq!(opened.origin.room, h.app.0.room().id);
    h.frame();
    assert!(h.find(Role::Label, "06:27").is_none(), "点图不能同时定位");
    // 定位后的原消息会自行绘制所有附件；本段只验证定位，不启动普通图片槽的下载。
    h.app.0.preferences.reading.manual_images = true;
    h.click(Role::Label, "被引用作者");
    h.settle();
    assert!(h.get(Role::Label, "06:27").rect().y < 240.0);
    assert_eq!(h.app.0.room().draft.text, "未发草稿");
}

#[test]
fn mixed_quote_keeps_readable_text_and_only_draws_visible_source_in_its_room() {
    let mut chat = Chat::connecting();
    let mut messages: Vec<_> = (1..90).map(message).collect();
    let caption = "<IcaAt qq=1001>@小林</IcaAt>，请看第一张图，再核对图里的标题、文字和设计稿";
    set_quote(messages.last_mut().unwrap(), "被引用作者", caption);
    let source = Message {
        id: 900,
        remote_id: "source".into(),
        text: caption.into(),
        images: vec![quote_picture([31, 173, 83]), quote_picture([41, 113, 223])],
        reply_files: [caption.encode_utf16().count() as u32, 0]
            .map(|order| MessageFile {
                file_type: "image/png".into(),
                order: Some(order),
                ..Default::default()
            })
            .into(),
        ..message(900)
    };
    chat.rooms = vec![
        Room {
            id: 1,
            account: 1,
            remote_id: -7,
            messages,
            ..Default::default()
        },
        Room {
            id: 2,
            account: 2,
            remote_id: -7,
            messages: vec![source.clone()],
            ..Default::default()
        },
    ];
    let mut h = Harness::with(Setup::new().size(300, 360), Timeline(chat));
    let readable = "@小林，请看第一张图，再核对图里的标题、文字和设计稿";
    h.get(Role::Label, readable);
    assert!(
        h.find(Role::Image, "引用图片").is_none(),
        "不能使用另一账号的同 ID 原消息"
    );

    h.app.0.room_mut().messages.insert(0, source);
    h.frame();
    let summary = h.get(Role::Label, readable).rect();
    assert!((24.0..=36.0).contains(&summary.h));
    h.get(Role::Image, "引用图片");
    assert!(
        solid_extent(h.snapshot(), 0x2971df, 10).is_some(),
        "应按原文混排顺序取图"
    );
    assert!(solid_extent(h.snapshot(), 0x1fad53, 10).is_none());

    let source = &mut h.app.0.room_mut().messages[0];
    source.mark_recalled(None);
    assert!(!source.images.is_empty(), "测试撤回仍持有字节时的渲染门禁");
    h.frame();
    assert!(h.find(Role::Image, "引用图片").is_none());
    h.get(Role::Label, readable);
}

fn set_ica_reply_display(chat: &mut Chat, dark: bool) {
    use crate::preferences::Display;
    chat.preferences.display = Display {
        dark: Some(dark),
        dark_palette: crate::preferences::ThemePalette::Ica,
        light_palette: crate::preferences::ThemePalette::Ica,
        ..Default::default()
    };
}

fn rgb(snapshot: &cpui::Snapshot, x: u32, y: u32) -> u32 {
    snapshot.pixels[(y * snapshot.width + x) as usize] & 0x00ff_ffff
}

/// 精确颜色像素的包围盒 `(left, top, right, bottom)`，含端点。
fn color_extent(snapshot: &cpui::Snapshot, color: u32) -> Option<(u32, u32, u32, u32)> {
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for y in 0..snapshot.height {
        for x in 0..snapshot.width {
            if rgb(snapshot, x, y) == color {
                bounds = Some(match bounds {
                    None => (x, y, x, y),
                    Some((l, t, r, b)) => (l.min(x), t.min(y), r.max(x), b.max(y)),
                });
            }
        }
    }
    bounds
}

/// 只统计连续横向实色段够长的色块，排除文字抗锯齿偶然命中的孤立背景色。
fn solid_extent(
    snapshot: &cpui::Snapshot,
    color: u32,
    min_run: u32,
) -> Option<(u32, u32, u32, u32)> {
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for y in 0..snapshot.height {
        let mut x = 0;
        while x < snapshot.width {
            if rgb(snapshot, x, y) != color {
                x += 1;
                continue;
            }
            let start = x;
            while x < snapshot.width && rgb(snapshot, x, y) == color {
                x += 1;
            }
            if x - start >= min_run {
                let (l, r) = (start, x - 1);
                bounds = Some(match bounds {
                    None => (l, y, r, y),
                    Some((bl, bt, br, bb)) => (bl.min(l), bt.min(y), br.max(r), bb.max(y)),
                });
            }
        }
    }
    bounds
}

fn inside(inner: (u32, u32, u32, u32), outer: (u32, u32, u32, u32)) -> bool {
    inner.0 >= outer.0 && inner.1 >= outer.1 && inner.2 <= outer.2 && inner.3 <= outer.3
}

#[test]
fn markdown_original_is_selectable_inert_and_local_to_one_message() {
    let mut chat = Chat::connecting();
    let raw = format!(
        "**原始标题**\n[操作](mqqapi://aio/inlinecmd?command={})",
        "%E6%B5%8B".repeat(20)
    );
    chat.rooms.push(Room {
        id: 1,
        messages: vec![
            Message {
                markdown: true,
                text: raw.clone(),
                button_rows: vec![vec![("指令按钮".into(), String::new())]],
                ..message(1)
            },
            Message {
                markdown: true,
                text: "**另一条**".into(),
                ..message(2)
            },
        ],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(400, 800), Timeline(chat));
    h.secondary_click(Role::Label, "原始标题");
    h.click(Role::MenuItem, "查看原文");
    h.settle();
    let rect = h.get(Role::Label, &raw).rect();
    assert!(
        rect.x + rect.w <= 400.0 && rect.h > 50.0,
        "原文应折行：{rect:?}"
    );
    h.get(Role::Label, "另一条");
    assert!(h.find(Role::Link, "操作").is_none());
    assert!(h.find(Role::Button, "指令按钮").is_none());
    let copy = h.click(Role::Button, "复制原文");
    assert_eq!(copy.clipboard.as_deref(), Some(raw.as_str()));
    h.click(Role::Button, "恢复排版");
    h.settle();
    h.get(Role::Link, "操作");
    h.get(Role::Button, "指令按钮");
    assert!(h.app.0.room().draft.is_empty());
}

#[test]
fn bot_markdown_renders_labels_and_only_prepares_commands_in_an_empty_draft() {
    let mut chat = Chat::connecting();
    let raw = [
        "[](%7B%22version%22%3A2%7D)",
        "[@小明](mqqapi://markdown/mention?at_type=1&at_tinyid=7)",
        "![图片 #120px #120px](https://example.invalid/p.png)",
        "##### 【[领取](mqqapi://aio/inlinecmd?command=%2Ftest%20&enter=true&reply=true)】",
        "",
        "> **今日任务**",
        "> [活动说明](https://example.invalid/details)",
    ]
    .join("\n");
    chat.rooms.push(Room {
        id: 1,
        messages: vec![Message {
            markdown: true,
            images: vec![quote_picture([255, 120, 40])],
            reply_files: vec![MessageFile {
                order: Some(6),
                ..Default::default()
            }],
            text: raw.clone(),
            button_rows: vec![vec![(
                "另一条指令".into(),
                "mqqapi://aio/inlinecmd?command=%2Fother".into(),
            )]],
            ..message(7)
        }],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(650, 820), Timeline(chat));
    h.get(Role::Image, "消息图片");
    h.get(Role::Label, "@小明");
    h.get(Role::Label, "今日任务");
    h.click(Role::Link, "活动说明");
    h.get(Role::Button, "浏览器打开");
    h.click(Role::Button, "取消");
    h.settle();
    for label in h.all(Role::Label) {
        let text = label.name().unwrap_or_default();
        assert!(
            !text.contains("%7B")
                && !text.contains("mqqapi:")
                && !text.contains("#120px")
                && !text.contains("#####"),
            "{text}"
        );
    }
    h.click(Role::Link, "领取");
    let room = h.app.0.room();
    assert_eq!(room.draft.text, "/test ");
    assert_eq!(room.reply.as_ref().unwrap().id, 7);
    assert_eq!(room.messages.len(), 1);
    h.click(Role::Button, "另一条指令");
    assert_eq!(h.app.0.room().draft.text, "/test ");
    h.secondary_click(Role::Label, "今日任务");
    let copied = h.click(Role::MenuItem, "复制文本");
    assert_eq!(copied.clipboard.as_deref(), Some(raw.as_str()));
    h.app.0.preferences.reading.density = Density::Plain;
    h.settle();
    h.get(Role::Label, "@小明");
    h.get(Role::Link, "领取");
}

#[test]
fn bot_markdown_wraps_inside_the_bubble_when_resized() {
    use crate::preferences::DisplayUi as _;

    let command = "超长指令文字".repeat(27);
    let quote = "这段不带空格的引用也需要换行。".repeat(9);
    let code = "W".repeat(100);
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![Message {
            text: format!(
                "[{command}](mqqapi://aio/inlinecmd?command=%2Ftest)\n> {quote}\n```\n{code}\n```"
            ),
            markdown: true,
            button_rows: vec![vec![("菜单".into(), String::new())]],
            ..message(1)
        }],
        ..Default::default()
    });
    set_ica_reply_display(&mut chat, false);
    let theme = chat.preferences.display.theme(false);
    let mut h = Harness::with(Setup::new().size(955, 900).theme(theme), Timeline(chat));
    for width in [955, 400] {
        h.resize(width, 900);
        h.settle();
        let (left, _, right, _) = solid_extent(h.snapshot(), 0xffffff, 32).unwrap();
        for line in [&command, &quote, &code] {
            let rect = h.get(Role::Label, line).rect();
            assert!(
                rect.x >= left as f32 && rect.x + rect.w <= (right + 1) as f32 && rect.h > 24.0,
                "正文应在气泡 {left}..={right} 内换行：{rect:?}"
            );
        }
        let ratio = (right - left + 1) as f32 / width as f32;
        assert!((0.75..=0.81).contains(&ratio), "气泡占比：{ratio}");
        h.get(Role::Button, "菜单");
    }
}

#[test]
fn invite_deep_link_wraps_inside_bubble_without_changing_copy() {
    let raw = format!(
        "[JSON][链接] mqqapi://group/invite_join?sample={}",
        "W".repeat(160)
    );
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![Message {
            text: raw.clone(),
            code: Some(serde_json::json!({"prompt": "邀请你加入群聊"})),
            ..message(1)
        }],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(300, 460), Timeline(chat));
    h.get(Role::Label, "邀请你加入群聊");
    let body = h.get(Role::Label, &raw).rect();
    assert!(
        body.w <= 210.0 && body.x + body.w < 300.0,
        "正文超出气泡: {body:?}"
    );
    assert!(body.h > 2.0 * 23.0, "无断点地址必须折到多行: {body:?}");
    h.secondary_click(Role::Label, &raw);
    let frame = h.click(Role::MenuItem, "复制文本");
    assert_eq!(frame.clipboard.as_deref(), Some(raw.as_str()));
}

#[test]
fn long_reply_quote_wraps_inside_bubble_preserves_arrow_and_locates_source() {
    use crate::preferences::DisplayUi as _;

    let mut light = Chat::connecting();
    let mut messages: Vec<_> = (1..90).map(message).collect();
    messages[0].remote_id = "source".into();
    let last = messages.last_mut().unwrap();
    set_quote(last, LONG_QUOTED_AUTHOR, LONG_QUOTED_BODY);
    light.rooms.push(Room {
        id: 1,
        messages,
        ..Default::default()
    });
    set_ica_reply_display(&mut light, false);
    let theme = light.preferences.display.theme(false);
    let mut h = Harness::with(Setup::new().size(300, 360).theme(theme), Timeline(light));

    let author = h.get(Role::Label, LONG_QUOTED_AUTHOR).rect();
    let body = h.get(Role::Label, LONG_QUOTED_BODY).rect();
    // 长作者让位给右上箭头，长正文只占两行摘要，而不是用不可断词撑宽整列。
    assert!(author.w <= 170.0, "作者行应截断在箭头左侧: {author:?}");
    assert!(body.w <= 189.0, "引用正文应在气泡内换行: {body:?}");
    assert!(
        (24.0..=36.0).contains(&body.h),
        "引用正文应保留两行摘要: {body:?}"
    );

    let snapshot = h.snapshot();
    let bubble = color_extent(snapshot, 0xffffff).expect("浅色接收气泡应可见");
    let quote = solid_extent(snapshot, 0xebebeb, 32).expect("浅色引用背景应可见");
    assert!(
        inside(quote, bubble),
        "引用背景 {quote:?} 不得画到气泡 {bubble:?} 外"
    );
    assert!(
        bubble.2 < snapshot.width - 1,
        "气泡不得突破窗口可用宽度: {bubble:?}"
    );
    assert!(
        snapshot.pixels.iter().any(|&p| p & 0x00ff_ffff == 0x6e6e6e),
        "正文应对齐 Electron 浅色 colorReply"
    );

    let arrow: Vec<_> = (quote.1..=quote.3)
        .flat_map(|y| (quote.0..=quote.2).map(move |x| (x, y)))
        .filter(|&(x, y)| x as f32 > author.x + author.w && rgb(snapshot, x, y) == 0x0a0a0a)
        .collect();
    assert!(
        !arrow.is_empty(),
        "右上跳转箭头应完整可见，不被作者或正文挤出"
    );
    let center = (
        arrow.iter().map(|&(x, _)| x).sum::<u32>() as f32 / arrow.len() as f32,
        arrow.iter().map(|&(_, y)| y).sum::<u32>() as f32 / arrow.len() as f32,
    );
    h.click_at(center);
    h.settle();
    assert!(
        h.get(Role::Label, &message(1).text).rect().y < 240.0,
        "点右上箭头仍应定位到较早的原消息"
    );

    let mut dark = Chat::connecting();
    let mut quoted = message(1);
    set_quote(&mut quoted, LONG_QUOTED_AUTHOR, LONG_QUOTED_BODY);
    dark.rooms.push(Room {
        id: 1,
        messages: vec![quoted],
        ..Default::default()
    });
    set_ica_reply_display(&mut dark, true);
    let theme = dark.preferences.display.theme(true);
    let h = Harness::with(Setup::new().size(300, 360).theme(theme), Timeline(dark));
    let snapshot = h.snapshot();
    let bubble = color_extent(snapshot, 0x22242a).expect("深色接收气泡应可见");
    let quote = solid_extent(snapshot, 0x1c1e22, 32).expect("深色引用背景应可见");
    assert!(
        inside(quote, bubble),
        "深色引用背景 {quote:?} 不得画到气泡 {bubble:?} 外"
    );
    assert!(
        snapshot.pixels.iter().any(|&p| p & 0x00ff_ffff == 0xd6d6d6),
        "正文应对齐 Electron 深色 colorReply"
    );
}

#[test]
fn short_reply_quote_keeps_compact_width_and_high_contrast_uses_theme_colors() {
    use crate::chat::shell::ChatColors;
    use crate::preferences::{Display, DisplayUi as _};
    use cpui::Color;

    let mut short = Chat::connecting();
    let mut quoted = message(1);
    set_quote(&mut quoted, "小林", SHORT_QUOTED_BODY);
    short.rooms.push(Room {
        id: 1,
        messages: vec![quoted],
        ..Default::default()
    });
    set_ica_reply_display(&mut short, false);
    let theme = short.preferences.display.theme(false);
    let short = Harness::with(Setup::new().size(460, 360).theme(theme), Timeline(short));
    let short_bubble = color_extent(short.snapshot(), 0xffffff).expect("短引用气泡应可见");

    let mut long = Chat::connecting();
    let mut quoted = message(1);
    set_quote(&mut quoted, "小林", LONG_QUOTED_BODY);
    long.rooms.push(Room {
        id: 1,
        messages: vec![quoted],
        ..Default::default()
    });
    set_ica_reply_display(&mut long, false);
    let theme = long.preferences.display.theme(false);
    let long = Harness::with(Setup::new().size(460, 360).theme(theme), Timeline(long));
    let long_bubble = color_extent(long.snapshot(), 0xffffff).expect("长引用气泡应可见");
    let width = |(l, _, r, _): (u32, u32, u32, u32)| r - l + 1;
    assert!(
        width(short_bubble) < width(long_bubble),
        "短引用应保持紧凑宽度，不强制撑满长引用的气泡宽度"
    );

    let contrast = Display {
        high_contrast: true,
        dark_palette: crate::preferences::ThemePalette::Ica,
        light_palette: crate::preferences::ThemePalette::Ica,
        ..Default::default()
    };
    for dark in [false, true] {
        let theme = contrast.theme(dark);
        let colors = ChatColors::for_display(theme, contrast);
        let expected_text = if dark {
            theme.foreground.alpha(0.84)
        } else {
            theme.muted_foreground
        };
        assert_eq!(
            colors.reply_author, theme.foreground,
            "高对比度保留主题作者色"
        );
        assert_eq!(
            colors.reply_text, expected_text,
            "高对比度保留主题派生的引用正文色"
        );
        assert_ne!(
            colors.reply_text,
            Color::hex(if dark { 0xd6d6d6 } else { 0x6e6e6e })
        );
    }
}

#[test]
fn multiselect_clicks_on_image_link_and_quote_pick_the_message_instead() {
    let mut chat = Chat::connecting();
    let source = Message {
        text: "从这里激活多选".into(),
        remote_id: "source".into(),
        ..message(1)
    };
    let image = Message {
        text: String::new(),
        images: vec![quote_picture([41, 113, 223])],
        ..message(2)
    };
    let link = "https://example.com/selection";
    let link_message = Message {
        text: link.into(),
        ..message(3)
    };
    let mut quote = message(4);
    set_quote(&mut quote, "不要跳转的引用", "只选中这一条回复");
    chat.rooms.push(Room {
        id: 1,
        messages: vec![source, image, link_message, quote],
        ..Default::default()
    });
    let mut h = Harness::with(
        Setup::new().size(900, 740),
        crate::App {
            chat,
            ..Default::default()
        },
    );
    h.secondary_click(Role::Label, "从这里激活多选");
    h.click(Role::MenuItem, "多选");
    h.settle();

    let image_click = h.click(Role::Image, "消息图片");
    assert!(image_click.open_windows.is_empty());
    assert!(h.app.chat.viewer.latest().is_none());
    h.click(Role::Link, link);
    assert!(h.find(Role::Dialog, "打开外部链接？").is_none());
    h.click(Role::Label, "不要跳转的引用");
    let room = h.app.chat.room();
    assert_eq!(room.selection.ordered(room), [1, 2, 3, 4]);
    h.get(Role::Label, "已选 4 条");

    h.secondary_click(Role::Image, "消息图片");
    h.get(Role::MenuItem, "复制图片");
    h.key(Key::Escape);
    h.click(Role::Button, "取消多选");
    h.click(Role::Image, "消息图片");
    assert!(h.app.chat.viewer.latest().is_some());
}

#[test]
fn multiselect_rectangle_adds_visible_rows_without_double_toggling_or_blocking_scroll() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: (1..=40)
            .map(|id| Message {
                text: format!("框选消息 {id:02}"),
                time: format!("12:{id:02}"),
                system: id == 36,
                hidden: id == 38,
                ..message(id)
            })
            .collect(),
        ..Default::default()
    });
    let mut h = Harness::with(
        Setup::new().size(900, 660),
        crate::App {
            chat,
            ..Default::default()
        },
    );
    let get =
        |h: &Harness<crate::App>, id| h.get(Role::Label, &format!("框选消息 {id:02}")).center();

    h.drag_at(get(&h, 35), get(&h, 39));
    assert!(!h.app.chat.room().selection.active());
    h.secondary_click(Role::Label, "框选消息 37");
    h.click(Role::MenuItem, "多选");
    h.settle();
    let start = get(&h, 35);
    let end = get(&h, 39);
    let end = (end.0 + 24.0, end.1);
    h.press_at(start);
    h.move_to(get(&h, 37));
    h.move_to(end);
    h.release_at(end);
    let picked = |h: &Harness<crate::App>| {
        let room = h.app.chat.room();
        assert_eq!(room.selection.ids.len(), room.selection.ordered(room).len());
        room.selection.ordered(room)
    };
    assert_eq!(picked(&h), [35, 37, 39]);
    h.get(Role::Label, "已选 3 条");

    h.click_at(end);
    assert_eq!(picked(&h), [35, 37]);
    h.click(Role::CheckBox, "选择消息：Ali 12:37");
    assert_eq!(picked(&h), [35]);
    h.get(Role::Label, "已选 1 条");

    h.scroll_at(get(&h, 37), 0.0, -360.0);
    h.settle();
    assert!(h.find(Role::Label, "框选消息 39").is_none());
    assert_eq!(picked(&h), [35]);
}
