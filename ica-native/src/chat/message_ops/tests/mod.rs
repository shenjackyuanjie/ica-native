use super::{Action, dialogs, events};
use crate::App;
use crate::bridge::Bridge;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Message, Room};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;

#[test]
fn copy_rechecks_visible_messages_in_room_order_and_cancel_preserves_drafts() {
    let mut chat = Chat::connecting();
    for id in [1, 2] {
        chat.rooms.push(Room {
            id,
            name: format!("会话 {id}"),
            group: true,
            messages: (1..=3)
                .map(|n| Message {
                    id: n,
                    author: "甲".into(),
                    time: format!("10:0{n}"),
                    text: format!("会话 {id} 消息 {n}"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
    }
    chat.room_mut().draft.text = "稍后继续".into();
    let mut h = Harness::with(
        Setup::new().size(980, 720),
        App {
            chat,
            ..Default::default()
        },
    );
    h.secondary_click(Role::Label, "会话 1 消息 3");
    h.click(Role::MenuItem, "多选");
    h.settle();
    h.click(Role::CheckBox, "选择消息：甲 10:01");
    h.click(Role::CheckBox, "选择消息：甲 10:02");
    h.click(Role::Button, "会话 2");
    assert!(h.find(Role::Button, "复制所选").is_none());
    h.click(Role::Button, "会话 1");
    h.app.chat.room_mut().messages[1].system = true;
    h.resize(380, 680);
    h.settle();
    for button in [
        "逐条转发",
        "合并转发",
        "批量撤回",
        "批量删除",
        "批量存图",
        "+1",
    ] {
        let rect = h.get(Role::Button, button).rect();
        assert!(
            rect.x >= 0.0 && rect.x + rect.w <= 380.0,
            "{button} 应放在窄窗可用范围内"
        );
    }
    let copied = h.click(Role::Button, "复制所选");
    assert_eq!(
        copied.clipboard.as_deref(),
        Some("甲 10:01\n会话 1 消息 1\n\n甲 10:03\n会话 1 消息 3")
    );
    h.settle();
    h.secondary_click(Role::Label, "会话 1 消息 1");
    h.click(Role::MenuItem, "多选");
    h.settle();
    assert!(h.click(Role::Button, "取消多选").clipboard.is_none());
    h.settle();
    assert!(!h.app.chat.room().selection.active());
    h.get(Role::MultilineTextInput, "消息输入框");
    assert_eq!(h.app.chat.room().draft.text, "稍后继续");
}

#[test]
fn batch_save_uses_unloaded_originals_and_preserves_existing_files() {
    use crate::app::demo::images::Sample;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    let mut h = Harness::with(Setup::new().size(1060, 840), App::default());
    h.click(Role::Button, "普通消息演练场");
    h.settle();
    let source = h.app.chat.room().messages.last().unwrap();
    assert!(
        source
            .images
            .iter()
            .all(|pic| pic.bytes.is_none() && pic.preview.is_some())
    );
    let target = tempfile::tempdir().unwrap();
    let existing = target.path().join("ica-image.png");
    fs::write(&existing, b"existing").unwrap();

    h.secondary_click(Role::Image, "消息图片 1/2");
    h.click(Role::MenuItem, "多选");
    let (dialog, _) = h.click(Role::Button, "批量存图").file_dialog.unwrap();
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 1);
    h.ctx.input.file_dialog = Some((dialog, vec![target.path().to_owned()]));
    h.settle();
    let saved = || {
        let mut images: Vec<_> = fs::read_dir(target.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "png") && *path != existing)
            .collect();
        images.sort_by_key(|path| path.file_stem().unwrap().to_os_string());
        images
    };
    let mut images = saved();
    let deadline = Instant::now() + Duration::from_secs(3);
    while images.len() < 2 && Instant::now() < deadline {
        crate::media::original_save::update(&mut h.app.chat, &[cpui::Window::MAIN]);
        std::thread::sleep(Duration::from_millis(10));
        h.settle();
        images = saved();
    }
    assert_eq!(images.len(), 2);
    for path in &images {
        let stem = path.file_stem().unwrap().to_str().unwrap();
        let timestamp = stem.strip_prefix("ica-image-").unwrap();
        let (timestamp, _) = timestamp.split_once(" (").unwrap_or((timestamp, ""));
        assert!(chrono::NaiveDateTime::parse_from_str(timestamp, "%Y%m%d-%H%M%S").is_ok());
    }
    assert_eq!(fs::read(existing).unwrap(), b"existing");
    assert_eq!(
        fs::read(&images[0]).unwrap(),
        Sample::RepeatBridge.original()
    );
    assert_eq!(fs::read(&images[1]).unwrap(), Sample::RepeatLake.original());
    assert!(!h.app.chat.room().selection.active());
}

#[test]
fn batch_plus_one_follows_history_order_without_sending_the_draft() {
    use std::time::{Duration, Instant};

    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        name: "多选演练".into(),
        messages: ["合成消息甲", "合成消息乙"]
            .into_iter()
            .enumerate()
            .map(|(i, text)| Message {
                id: (i + 1) as u64,
                author: "演练者".into(),
                time: format!("10:0{i}"),
                text: text.into(),
                quote_id: (i == 1).then(|| "原被引用消息".into()),
                quote: (i == 1).then(|| "原作者：较早的消息".into()),
                quote_author: (i == 1).then(|| "原作者".into()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    });
    chat.room_mut().draft.text = "保留这份草稿".into();
    let mut h = Harness::with(
        Setup::new().size(700, 720),
        App {
            chat,
            ..Default::default()
        },
    );
    h.secondary_click(Role::Label, "合成消息乙");
    h.click(Role::MenuItem, "多选");
    h.click(Role::CheckBox, "选择消息：演练者 10:00");
    h.click(Role::Button, "+1");
    let deadline = Instant::now() + Duration::from_secs(3);
    while h.app.chat.room().messages.len() < 4 && Instant::now() < deadline {
        super::poll_repeats(&mut h.app.chat);
        std::thread::sleep(Duration::from_millis(10));
        h.settle();
    }
    let room = h.app.chat.room();
    assert_eq!(
        room.messages[2..]
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>(),
        ["合成消息甲", "合成消息乙"]
    );
    assert!(room.messages[2].quote_id.is_none());
    assert_eq!(room.messages[3].quote_id.as_deref(), Some("原被引用消息"));
    assert_eq!(room.draft.text, "保留这份草稿");
}

#[test]
fn text_plus_one_replies_to_the_unloaded_target_instead_of_the_draft() {
    let (mut app, mut commands) = repeat_chat();
    let room = app.chat.room_mut();
    room.draft.text = "当前草稿".into();
    room.reply = Some(Message {
        id: 9,
        remote_id: "草稿回复目标".into(),
        ..Default::default()
    });
    let msg = Message {
        id: 7,
        remote_id: "被加一的消息".into(),
        text: "回复正文".into(),
        quote_id: Some("未加载的原消息".into()),
        quote: Some("原作者：原消息摘要".into()),
        quote_author: Some("原作者".into()),
        raw_msg: Some(json!([{"type":"reply","data":{"id":"未加载的原消息"}}])),
        ..Default::default()
    };
    room.messages.push(msg.clone());
    assert_eq!(super::repeat::submit(&mut app.chat, 0, msg), Ok(true));
    let sent = std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            IcaCommand::SendMessage(message) => Some(message),
            _ => None,
        })
        .expect("应发送文字 +1");
    assert_eq!(sent.room_id, -99);
    assert_eq!(sent.content, "回复正文");
    let reply = sent.reply_to.expect("必须回复原目标");
    assert_eq!(reply.msg_id, "未加载的原消息");
    assert_eq!(reply.content, "原消息摘要");
    let room = app.chat.room();
    assert_eq!(room.draft.text, "当前草稿");
    assert_eq!(room.reply.as_ref().unwrap().remote_id, "草稿回复目标");
}

#[test]
fn mixed_plus_one_waits_for_all_originals_and_only_sends_once() {
    let (mut app, mut cmds) = repeat_chat();
    let caption = "开头😀中间结束";
    let msg = Message {
        id: 7,
        remote_id: "合成图".into(),
        author: "甲".into(),
        text: caption.into(),
        // 旧桥只在原始链里带引用；回复段不是正文，仍需重建图文。
        raw_msg: Some(json!([
            {"type":"reply","data":{"id":"原图文引用"}},
            {"type":"image","data":{"file":"first"}},
            {"type":"image","data":{"file":"second"}}
        ])),
        images: ["first", "second"]
            .map(|id| crate::model::Picture {
                preview: Some(std::sync::Arc::from(
                    &include_bytes!("../../../app/demo/lake.png")[..],
                )),
                remote: crate::media::Remote::parse(&format!(
                    "https://gchat.qpic.cn/download?fileid={id}"
                )),
                ..Default::default()
            })
            .into(),
        reply_files: [4, 6]
            .into_iter()
            .map(|order| crate::ica::types::files::MessageFile {
                file_type: "image/png".into(),
                order: Some(order),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    app.chat.room_mut().reply = Some(msg.as_reference());
    app.chat.room_mut().messages.push(msg.clone());
    assert_eq!(super::repeat::submit(&mut app.chat, 0, msg), Ok(false));
    assert!(app.chat.room().messages[0].images.iter().all(|p| p.loading));
    let take_sends = |cmds: &mut tokio::sync::mpsc::UnboundedReceiver<IcaCommand>| {
        std::iter::from_fn(|| cmds.try_recv().ok())
            .filter(|command| {
                matches!(
                    command,
                    IcaCommand::SendImageMessage { .. }
                        | IcaCommand::SendMultiImageMessage { .. }
                        | IcaCommand::SendRawMessage { .. }
                        | IcaCommand::SendRawMessageTracked { .. }
                        | IcaCommand::SendMessage(_)
                )
            })
            .collect::<Vec<_>>()
    };
    assert!(take_sends(&mut cmds).is_empty(), "缩略图不能作为原图发送");
    for (index, original) in [
        &include_bytes!("../../../app/demo/city.png")[..],
        &include_bytes!("../../../app/demo/summit.png")[..],
    ]
    .into_iter()
    .enumerate()
    {
        let photo = &mut app.chat.room_mut().messages[0].images[index];
        photo.bytes = Some(std::sync::Arc::from(original));
        photo.loading = false;
        super::poll_repeats(&mut app.chat);
        if index == 0 {
            assert!(take_sends(&mut cmds).is_empty(), "还缺一张原图");
        }
    }
    match take_sends(&mut cmds).as_slice() {
        [
            IcaCommand::SendMultiImageMessage {
                room_id: -99,
                content,
                reply_to: Some(reply),
                images,
                orders,
                ..
            },
        ] => {
            assert_eq!(content, caption);
            assert_eq!(reply.msg_id, "原图文引用");
            assert_eq!(images.len(), 2);
            assert_eq!(orders.as_deref(), Some([4, 6].as_slice()));
        }
        _ => panic!("应只在来源会话提交一条完整图文"),
    }
    assert!(app.chat.room().reply.is_some());
    super::poll_repeats(&mut app.chat);
    assert!(take_sends(&mut cmds).is_empty());
}

#[test]
fn plus_one_does_not_clear_an_applied_limit_or_send_an_older_cached_original() {
    let (mut app, mut commands) = repeat_chat();
    let chat = &mut app.chat;
    chat.preferences.reading.chat_image_limit_mib = 8;
    chat.preferences.reading.archive_large_chat_images = true;
    let limit = chat
        .preferences
        .committed_reading()
        .chat_image_limit_bytes();
    let limited = crate::media::ChatImageLimit::Configured(limit);
    chat.room_mut().messages.push(Message {
        id: 7,
        text: "合成图文".into(),
        images: vec![crate::model::Picture {
            remote: crate::media::Remote::parse("https://gchat.qpic.cn/download?fileid=demo"),
            image_limit: Some(limited),
            ..Default::default()
        }],
        ..Default::default()
    });
    while commands.try_recv().is_ok() {}
    let msg = chat.room().messages[0].clone();
    assert_eq!(
        super::repeat::submit(chat, 0, msg),
        Err(crate::media::REPEAT_DOWNLOAD_LIMIT)
    );
    let picture = &mut chat.room_mut().messages[0].images[0];
    assert_eq!(picture.image_limit, Some(limited));
    assert!(!picture.loading);
    // 原图在调低限额前已经下载，仍不能作为本次 +1 的载荷。
    picture.image_limit = None;
    picture.bytes = Some(vec![0; limit as usize + 1].into());
    let msg = chat.room().messages[0].clone();
    assert_eq!(
        super::repeat::submit(chat, 0, msg),
        Err(crate::media::REPEAT_DOWNLOAD_LIMIT)
    );
    assert!(commands.try_recv().is_err());
}

#[test]
fn renewal_never_forwards_a_replaced_chain_or_a_cleared_attachment() {
    let (mut app, mut commands) = repeat_chat();
    let apply = |app: &mut App, event, payload| {
        app.chat
            .bridge
            .as_ref()
            .unwrap()
            .inject(BridgeEvent::from_protocol("1", event, payload));
        cpui::doctest::update(|control| cpui::App::update(app, control));
    };
    let old_image = "https://gchat.qpic.cn/download?fileid=old";
    let file = json!({"type":"image/png", "url":old_image});
    apply(
        &mut app,
        "addMessage",
        json!([{"roomId":-99,"message":{
            "_id":"renew-test","senderId":10002,"username":"演练者","content":"旧文", "time":1700000001,
            "files":[file.clone()], "file":file,
            "message":[{"type":"text","data":{"text":"旧文"}},{"type":"image","data":{"url":old_image}}]
        }}]),
    );
    let source = app.chat.room().messages.last().unwrap();
    let (id, version) = (source.id, source.content_version);
    assert!(source.raw_msg.is_some() && !source.images.is_empty());
    apply(
        &mut app,
        "renewMessage",
        json!({"roomId":-99,"messageId":"renew-test",
        "message":{"content":"更新的正文","files":[]}}),
    );
    let row = app
        .chat
        .room()
        .messages
        .iter()
        .find(|msg| msg.id == id)
        .unwrap()
        .clone();
    assert_ne!(row.content_version, version);
    assert_eq!(
        dialogs::build_forward_node(&row, false)["message"],
        json!([{"type":"text","data":{"text":"更新的正文"}}])
    );
    assert_eq!(super::repeat::submit(&mut app.chat, 0, row), Ok(true));
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command, IcaCommand::SendMessage(wire) if wire.content == "更新的正文"
        ))
    );
}

#[test]
fn plus_one_checks_attachments_before_replaying_a_raw_chain() {
    let (mut app, mut commands) = repeat_chat();
    let mut message = Message {
        text: "合成图文".into(),
        raw_msg: Some(json!([
            {"type":"text","data":{"text":"合成图文"}},
            {"type":"record","data":{"file":"未验证的语音标记"}}
        ])),
        ..Default::default()
    };
    assert!(super::repeat::submit(&mut app.chat, 0, message.clone()).is_err());
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command,
            IcaCommand::SendRawMessage { .. } | IcaCommand::SendMessage(_)
        ))
    );

    let image = "https://gchat.qpic.cn/download?fileid=demo";
    message.raw_msg = Some(json!([
        {"type":"text","data":{"text":"合成图文"}},
        {"type":"image","data":{"url":image,"unused":"原始链未校验字段"}}
    ]));
    assert_eq!(super::repeat::submit(&mut app.chat, 0, message), Ok(true));
    assert!(
        std::iter::from_fn(|| commands.try_recv().ok()).any(|command| matches!(
            command, IcaCommand::SendRawMessage { room_id: -99, content }
            if content == json!([
                {"type":"text","data":{"text":"合成图文"}},
                {"type":"image","data":{"file":image,"type":"image"}}
            ])
        ))
    );
}

#[test]
fn raw_plus_one_keeps_one_reply_and_never_reuses_a_hidden_target() {
    let (mut app, mut commands) = repeat_chat();
    let source = Message {
        text: "合成回复".into(),
        quote_id: Some("12".into()),
        raw_msg: Some(json!([
            {"type":"reply","data":{"id":12}},
            {"type":"reply","data":{"id":"不匹配的目标"}},
            {"type":"text","data":{"text":"合成回复"}}
        ])),
        ..Default::default()
    };
    assert_eq!(
        super::repeat::submit(&mut app.chat, 0, source.clone()),
        Ok(true)
    );
    let mut raw = || {
        std::iter::from_fn(|| commands.try_recv().ok())
            .find_map(|command| match command {
                IcaCommand::SendRawMessage {
                    room_id: -99,
                    content,
                } => Some(content),
                _ => None,
            })
            .expect("应发送原始消息链")
    };
    assert_eq!(
        raw(),
        json!([
            {"type":"reply","data":{"id":12}},
            {"type":"text","data":{"text":"合成回复"}}
        ])
    );

    app.chat.room_mut().messages.push(Message {
        remote_id: "12".into(),
        hidden: true,
        ..Default::default()
    });
    assert_eq!(super::repeat::submit(&mut app.chat, 0, source), Ok(true));
    assert_eq!(raw(), json!([{"type":"text","data":{"text":"合成回复"}}]));
    assert_eq!(
        super::repeat::submit(
            &mut app.chat,
            0,
            Message {
                text: "脱敏后的回复".into(),
                wire: Some(std::sync::Arc::new(json!({"replyMessage":{"_id":"12"}}))),
                raw_msg: Some(json!([
                    {"type":"reply","data":{"id":"不同的目标"}},
                    {"type":"text","data":{"text":"脱敏后的回复"}}
                ])),
                ..Default::default()
            },
        ),
        Ok(true)
    );
    assert_eq!(
        raw(),
        json!([{"type":"text","data":{"text":"脱敏后的回复"}}])
    );
}

#[test]
fn card_plus_one_uses_source_instead_of_sending_its_preview() {
    let (mut app, mut cmds) = repeat_chat();
    let card = r#"{"app":"com.tencent.structmsg","prompt":"演示卡片"}"#;
    let msg = Message {
        code: Some(json!(card)),
        text: "[卡片占位]".into(),
        quote_id: Some("卡片回复目标".into()),
        raw_msg: Some(json!([{"type":"text","data":{"text":"[卡片占位]"}}])),
        ..Default::default()
    };
    assert_eq!(
        super::repeat::submit(&mut app.chat, 0, msg.clone()),
        Ok(true)
    );
    assert!(std::iter::from_fn(|| cmds.try_recv().ok()).any(|command| {
        matches!(command, IcaCommand::SendRawMessage { room_id: -99, content }
        if content == json!([
            {"type":"reply","data":{"id":"卡片回复目标"}},
            {"type":"json","data":{"data":card}}
        ]))
    }));
    let unsupported = Message {
        code: Some(json!("损坏的卡片源码")),
        ..msg
    };
    assert!(super::repeat::submit(&mut app.chat, 0, unsupported).is_err());
    assert!(cmds.try_recv().is_err(), "不能退化成卡片的文字占位");
}

fn repeat_chat() -> (App, tokio::sync::mpsc::UnboundedReceiver<IcaCommand>) {
    let (bridge, mut cmds) = Bridge::simulated(1);
    bridge.inject(BridgeEvent::from_protocol(
        "1",
        "onlineData",
        json!([{"uin":10001,"online":true}]),
    ));
    bridge.inject(BridgeEvent::from_protocol("1", "setAllRooms", json!([[{"roomId":-99,"roomName":"图片验收","index":0,"unreadCount":0,"priority":3,"utime":1,"lastMessage":{}}]])));
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    cpui::doctest::update(|ctrl| cpui::App::update(&mut app, ctrl));
    (app, cmds.remove(0))
}

#[test]
fn edit_resend_hide_reveal_and_reactions_follow_account_isolation() {
    const FIRST: &[u8] = include_bytes!("../../../app/demo/city.png");
    const SECOND: &[u8] = include_bytes!("../../../app/demo/lake.png");
    const EXTRA: &[u8] = include_bytes!("../../../app/demo/summit.png");
    let dir = tempfile::tempdir().unwrap();
    let extra = dir.path().join("追加.png");
    std::fs::write(&extra, EXTRA).unwrap();
    let (bridge, mut cmds) = Bridge::simulated(1);
    let mut chat = Chat::new(Some(bridge));
    {
        let b = chat.bridge.as_mut().unwrap();
        b.inject(BridgeEvent::from_protocol(
            "1",
            "onlineData",
            json!([{"uin": 10001, "online": true}]),
        ));
        b.inject(BridgeEvent::from_protocol(
            "1",
            "setAllRooms",
            json!([[{
                "roomId": -99,
                "roomName": "测试群",
                "index": 0,
                "unreadCount": 0,
                "priority": 3,
                "utime": 1000,
                "lastMessage": {}
            }]]),
        ));
    }
    let mut b = chat.bridge.take().unwrap();
    b.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    chat.bridge = Some(b);
    chat.route_updates();
    while cmds[0].try_recv().is_ok() {}

    chat.rooms[0].messages.push(Message {
        id: 1,
        remote_id: "m1".into(),
        sender_id: 10001,
        author: "我".into(),
        mine: true,
        text: "原文".into(),
        images: [FIRST, SECOND].map(crate::model::Picture::local).into(),
        quote_id: Some("未加载的原消息".into()),
        quote_author: Some("原发言人".into()),
        quote: Some("原发言人：原消息摘要".into()),
        ..Default::default()
    });

    let mut h = Harness::with(
        Setup::new().size(980, 720),
        App {
            chat,
            ..Default::default()
        },
    );
    assert!(matches!(
        cmds[0].try_recv(),
        Ok(IcaCommand::FetchGroupInfo { .. })
    ));
    h.click(Role::MultilineTextInput, "消息输入框");
    h.key(Key::Up);
    assert_eq!(h.app.chat.room().draft.text, "原文");
    h.get(Role::Label, "原发言人：原消息摘要");
    h.key(Key::Escape);
    assert!(h.app.chat.room().draft.editing.is_none() && h.app.chat.room().reply.is_none());
    h.key(Key::Up);
    h.shortcut(Shortcut::command('a'));
    h.type_text("改后");
    h.ctx.input.dropped = vec![extra];
    h.frame();
    h.ctx.input.dropped.clear();
    h.key(Key::Enter);
    let IcaCommand::EditAndResendMessage {
        message,
        images,
        message_id,
    } = cmds[0].try_recv().unwrap()
    else {
        panic!("应提交编辑重发命令");
    };
    assert_eq!(message_id, "m1");
    assert_eq!(message.content, "改后");
    assert_eq!(
        images
            .iter()
            .map(|(mime, data)| (mime.as_str(), data.as_ref()))
            .collect::<Vec<_>>(),
        [
            ("image/png", FIRST),
            ("image/png", SECOND),
            ("image/png", EXTRA)
        ],
    );
    let reply = message.reply_to.expect("编辑重发应携带引用");
    assert_eq!(reply.msg_id, "未加载的原消息");
    assert_eq!(reply.sender_name, "原发言人");
    assert_eq!(reply.content, "原消息摘要");
    h.key(Key::Enter);
    assert!(cmds[0].try_recv().is_err(), "在途编辑不能重复提交");

    // 提交失败时应恢复草稿到 edits
    events::event(
        &mut h.app.chat,
        10001,
        &BridgeEvent::from_protocol(
            "1",
            "editSendResult",
            json!({"roomId": -99, "messageId": "m1", "accepted": false}),
        ),
    );
    assert_eq!(
        h.app.chat.rooms[0]
            .selection
            .extra
            .edits
            .get(&1)
            .map(String::as_str),
        Some("改后")
    );
    h.key(Key::Enter);
    assert!(cmds[0].try_recv().is_err(), "结果未确认时不能自动重试");

    // 显隐与反应
    h.app.chat.rooms[0].selection.extra.pending.insert(
        "m1".into(),
        events::Pending {
            local: 1,
            action: Action::Reveal,
            edit: String::new(),
            rollback: None,
            needs_fetch: false,
            fetching: false,
        },
    );
    assert!(h.app.chat.rooms[0].selection.revealing("m1"));
    events::event(
        &mut h.app.chat,
        10001,
        &BridgeEvent::from_protocol(
            "1",
            "revealMessage",
            json!({"roomId": -99, "messageId": "m1"}),
        ),
    );
    assert!(!h.app.chat.rooms[0].selection.revealing("m1"));
}

#[test]
fn image_edit_waits_for_the_original_without_automatically_submitting() {
    use crate::media::{ChatImageLimit, Remote};
    use crate::model::Picture;

    const ORIGINAL: &[u8] = include_bytes!("../../../app/demo/city.png");
    let (mut app, mut commands) = repeat_chat();
    let limit = app
        .chat
        .preferences
        .committed_reading()
        .chat_image_limit_bytes();
    app.chat.room_mut().messages.push(Message {
        id: 7,
        remote_id: "图片消息".into(),
        mine: true,
        images: vec![Picture {
            remote: Remote::parse("https://gchat.qpic.cn/download?fileid=fixture"),
            preview: Some((&include_bytes!("../../../app/demo/lake.png")[..]).into()),
            loading: true, // 合成原图任务仍在途，不访问 QQ 图片服务。
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(980, 720), app);
    while commands.try_recv().is_ok() {}
    h.click(Role::MultilineTextInput, "消息输入框");
    h.key(Key::Up);
    assert!(h.app.chat.room().draft.editing.is_some());
    h.key(Key::Enter);
    assert!(commands.try_recv().is_err(), "只有预览时不得重发或撤回");

    let pic = &mut h.app.chat.room_mut().messages[0].images[0];
    pic.loading = false;
    pic.image_limit = Some(ChatImageLimit::Configured(limit));
    h.click(Role::Button, "发送消息");
    assert!(commands.try_recv().is_err(), "原图超限时不得重发或撤回");

    let pic = &mut h.app.chat.room_mut().messages[0].images[0];
    pic.image_limit = None;
    pic.bytes = Some(ORIGINAL.into());
    h.settle();
    h.key(Key::Enter);
    assert!(
        commands.try_recv().is_err(),
        "原图就绪不应恢复之前的按键提交"
    );
    h.click(Role::Button, "发送消息");
    let IcaCommand::EditAndResendMessage {
        message, images, ..
    } = commands.try_recv().unwrap()
    else {
        panic!("显式提交后应重发纯图片消息");
    };
    assert!(message.content.is_empty());
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].1.as_ref(), ORIGINAL);
    assert!(commands.try_recv().is_err(), "提交命令外不应另发撤回");
}

#[test]
fn merged_forward_anonymizes_sender_and_raw_card_validates_syntax() {
    let msg = Message {
        id: 7,
        remote_id: "r7".into(),
        sender_id: 4242,
        author: "张三".into(),
        text: "秘密内容".into(),
        timestamp_ms: 1_700_000_000_000,
        ..Default::default()
    };
    let named = dialogs::build_forward_node(&msg, false);
    assert_eq!(named["nickname"], "张三");
    assert_eq!(named["user_id"], 4242);

    let anon = dialogs::build_forward_node(&msg, true);
    assert_eq!(anon["nickname"], "匿名成员");
    assert_eq!(anon["user_id"], 10000);

    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        name: "演示".into(),
        messages: vec![msg],
        ..Default::default()
    });
    let mut h = Harness::with(
        Setup::new().size(980, 720),
        App {
            chat,
            ..Default::default()
        },
    );
    h.shortcut(Shortcut::command('j').shift());
    h.settle();
    h.click(Role::MultilineTextInput, "卡片源码输入");
    h.type_text("{invalid");
    h.click(Role::Button, "发送卡片");
    h.settle();
    h.get(Role::Label, "JSON 格式无效，请检查括号与引号");
}

#[test]
fn forward_feedback_distinguishes_missing_targets_rejections_partial_and_queued_only() {
    use dialogs::ForwardOutcome;
    use dialogs::ForwardOutcome::{AllQueued, NoTargets, NoneQueued, Partial};

    // 只有全部目标进入命令通道才给中性等待提示；其他情况都必须留在告警路径。
    assert_eq!(ForwardOutcome::classify(0, 0), NoTargets);
    assert_eq!(ForwardOutcome::classify(0, 3), NoneQueued);
    assert_eq!(
        ForwardOutcome::classify(1, 3),
        Partial {
            queued: 1,
            skipped: 2
        }
    );
    assert_eq!(ForwardOutcome::classify(3, 3), AllQueued { queued: 3 });
}

#[test]
fn remove_ack_tracks_own_request_room_and_broadcast_stays_in_account() {
    let mut chat = Chat::connecting();
    let msg = |id: u64, remote_id: &str, text: &str| Message {
        id,
        remote_id: remote_id.into(),
        text: text.into(),
        ..Default::default()
    };
    chat.rooms.push(Room {
        id: 1,
        account: 0,
        remote_id: -7,
        messages: vec![msg(1, "a", "甲"), msg(2, "x", "未请求")],
        ..Default::default()
    });
    chat.rooms.push(Room {
        id: 2,
        account: 0,
        remote_id: -8,
        messages: vec![msg(3, "b", "乙")],
        ..Default::default()
    });
    chat.rooms.push(Room {
        id: 3,
        account: 1,
        remote_id: -7,
        messages: vec![msg(4, "a", "别的账号同号消息")],
        ..Default::default()
    });
    for (room, request_id, ids) in [(0usize, 11u64, "a"), (1, 22, "b")] {
        let remote_room = chat.rooms[room].remote_id;
        let local_room_id = chat.rooms[room].id;
        chat.rooms[room].selection.extra.pending_deletes.insert(
            remote_room,
            events::PendingDelete {
                request_id: Some(request_id),
                local_room_id,
                remote_room,
                message_ids: vec![ids.to_owned()],
                generation: 0,
            },
        );
    }
    // 请求 22 的回执只删除房间 2，不碰同账号房间 1 的待确认请求。
    events::event(
        &mut chat,
        1001,
        &BridgeEvent::from_protocol(
            "0",
            "socketApiResponse",
            json!({"event": "removeMessages", "requestId": 22, "ack": [{"ok": true, "removedIds": ["b"]}]}),
        ),
    );
    assert_eq!(chat.rooms[0].messages.len(), 2);
    assert!(
        chat.rooms[0]
            .selection
            .extra
            .pending_deletes
            .contains_key(&-7)
    );
    assert!(chat.rooms[1].messages.is_empty());
    assert!(chat.rooms[1].selection.extra.pending_deletes.is_empty());
    // 迟到/错配请求号的回执不改任何本地状态。
    let status = chat.status.clone();
    events::event(
        &mut chat,
        1001,
        &BridgeEvent::from_protocol(
            "0",
            "socketApiResponse",
            json!({"event": "removeMessages", "requestId": 99, "ack": [{"ok": true, "removedIds": ["a"]}]}),
        ),
    );
    assert_eq!(chat.rooms[0].messages.len(), 2);
    assert_eq!(chat.status, status);
    // 跨端广播带 roomId：只影响本账号对应房间，另一个账号同 roomId/消息 ID 不动。
    events::event(
        &mut chat,
        1001,
        &BridgeEvent::from_protocol(
            "0",
            "removeMessages",
            json!({"roomId": -7, "messageIds": ["a", "x", "a"]}),
        ),
    );
    assert!(chat.rooms[0].messages.is_empty());
    assert_eq!(chat.rooms[2].messages.len(), 1);
    // 标记未读以 Bridge 返回的权威未读数为准，而不是当前行数猜测。
    chat.rooms[2].manual_unread = false;
    chat.rooms[2].unread = 0;
    chat.rooms[2].selection.extra.mark_unread.insert(
        77,
        events::MarkUnreadRequest {
            local_room_id: 3,
            remote_room: -7,
            generation: 0,
            fallback_count: 99,
        },
    );
    events::event(
        &mut chat,
        2002,
        &BridgeEvent::from_protocol(
            "1",
            "socketApiResponse",
            json!({"event": "markMessageUnread", "requestId": 77, "ack": [5]}),
        ),
    );
    assert_eq!(chat.rooms[2].unread, 5);
    assert!(chat.rooms[2].manual_unread);
}
