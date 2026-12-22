//! 只走真实适配器的内存命令通道；不加载用户数据。

use super::*;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::Chat;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;

fn emit(chat: &mut Chat, account: usize, name: &str, payload: Value) {
    let bridge = chat.bridge.as_mut().unwrap();
    bridge.inject(BridgeEvent::from_protocol(
        account.to_string(),
        name,
        payload,
    ));
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
}

#[test]
fn consecutive_sends_survive_foreign_echo_failure_and_disconnect_without_replaying() {
    let (bridge, mut commands) = Bridge::simulated(2);
    let mut chat = Chat::new(Some(bridge));
    for account in 1..=2 {
        emit(
            &mut chat,
            account,
            "onlineData",
            json!([{"uin":account,"online":true}]),
        );
        emit(
            &mut chat,
            account,
            "setAllRooms",
            json!([[{
                "roomId":-7,"roomName":"示例群","index":0,"unreadCount":0,
                "priority":1,"utime":1,"lastMessage":{}
            }]]),
        );
    }
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    assert!(chat.send(Message {
        text: "第一份".into(),
        ..Default::default()
    }));
    let photo = Picture::local(include_bytes!("../../app/demo/city.png").as_slice());
    assert!(chat.send(Message {
        text: "第二份".into(),
        images: vec![photo.clone(), photo],
        ..Default::default()
    }));
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendMessage(_))
    ));
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendMultiImageMessage { .. })
    ));
    chat.rooms[0].draft.text = "新输入".into();
    chat.select(1);
    chat.room_mut().draft.text = "另一个账号".into();
    emit(
        &mut chat,
        1,
        "addMessage",
        json!([{"roomId":-7,"message":{
            "_id":"其他设备","senderId":1,"username":"自己","content":"无关回显"
        }}]),
    );
    emit(
        &mut chat,
        1,
        "commandFailed",
        json!({"kind":"sendMessage","roomId":-7}),
    );
    emit(&mut chat, 1, "socketDisconnected", Value::Null);
    assert_eq!(chat.room().draft.text, "另一个账号");
    let room = &mut chat.rooms[0];
    let state = chat
        .bridge
        .as_mut()
        .unwrap()
        .sessions
        .get_mut(&1)
        .unwrap()
        .rooms
        .get_mut(&-7)
        .unwrap();
    assert!(!state.pending.restore(0, room));
    assert_eq!(room.draft.text, "新输入");
    room.draft.text.clear();
    assert!(state.pending.restore(0, room));
    assert_eq!(room.draft.text, "第一份");
    room.draft.text.clear();
    assert!(state.pending.restore(0, room));
    assert_eq!(room.draft.text, "第二份");
    assert!(state.pending.entries.is_empty());
    assert!(commands[0].try_recv().is_err());
}

fn connected() -> (Chat, Vec<mpsc::UnboundedReceiver<IcaCommand>>) {
    let (bridge, mut commands) = Bridge::simulated(1);
    let mut chat = Chat::new(Some(bridge));
    emit(&mut chat, 1, "onlineData", json!([{"uin":1,"online":true}]));
    emit(
        &mut chat,
        1,
        "setAllRooms",
        json!([[{
            "roomId":-7,"roomName":"示例群","index":0,"unreadCount":0,
            "priority":1,"utime":1,"lastMessage":{}
        }]]),
    );
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    (chat, commands)
}

#[test]
fn file_failure_keeps_its_attachment_without_touching_another_draft_or_replaying() {
    let (mut chat, mut commands) = connected();
    let path = std::env::temp_dir().join(format!("ica-file-outbox-{}.bin", std::process::id()));
    let fixture = b"outbox fixture";
    let mut file = std::fs::File::create_new(&path).unwrap();
    std::io::Write::write_all(&mut file, fixture).unwrap();
    drop(file);
    let pending = PendingFile {
        name: path.file_name().unwrap().to_str().unwrap().into(),
        path: path.clone(),
        size: fixture.len() as u64,
        file_type: "application/octet-stream".into(),
    };
    let submitted = chat.send(Message {
        text: "文件正文".into(),
        pending_file: Some(pending),
        ..Default::default()
    });
    let command = commands[0].try_recv();
    std::fs::remove_file(&path).unwrap();
    assert!(submitted);
    assert!(matches!(
        command,
        Ok(IcaCommand::SendFileMessage { room_id: -7, .. })
    ));

    // 另一设备的同文纯文本不能核销普通文件；文件失败也不能自动覆盖当前的新稿。
    emit(
        &mut chat,
        1,
        "addMessage",
        own_echo("另一条文字", "文件正文", 0),
    );
    chat.room_mut().draft.text = "新草稿".into();
    emit(
        &mut chat,
        1,
        "commandFailed",
        json!({
            "kind":"sendFileMessage","roomId":-7,"status":"uploadFailed","message":"不可直接显示"
        }),
    );
    assert!(chat.status.contains("文件未提交"));
    assert!(!chat.status.contains("不可直接显示"));
    assert_eq!(chat.room().draft.text, "新草稿");
    let (room, pending) = split(&mut chat);
    room.draft.text.clear();
    assert!(pending.restore(0, room));
    assert_eq!(room.draft.message_parts().pending_file.unwrap().path, path);
    assert!(commands[0].try_recv().is_err());
}

fn state(chat: &mut Chat) -> &mut Outbox {
    split(chat).1
}

/// 同时拿到会话与它自己的副本队列：两个字段互不重叠，可以分别借用。
fn split(chat: &mut Chat) -> (&mut Room, &mut Outbox) {
    let pending = &mut chat
        .bridge
        .as_mut()
        .unwrap()
        .sessions
        .get_mut(&1)
        .unwrap()
        .rooms
        .get_mut(&-7)
        .unwrap()
        .pending;
    (&mut chat.rooms[0], pending)
}

/// 副本是否已绑定候选回显。
fn bound(chat: &mut Chat) -> Vec<bool> {
    state(chat)
        .entries
        .iter()
        .map(|entry| entry.echo.is_bound())
        .collect()
}

/// 自己发送的图文消息在真实 Bridge 上只回正文与图片附件：转码改不了数量。
fn own_echo(id: &str, content: &str, images: usize) -> Value {
    let files: Vec<Value> = (0..images)
        .map(|index| {
            json!({
                "type":"image/jpeg",
                "url":format!("https://gchat.qpic.cn/gchatpic_new/0/0-0-{index}/0"),
                "name":format!("{id}-{index}.jpg"),
            })
        })
        .collect();
    json!([{"roomId":-7,"message":{
        "_id":id,"senderId":1,"username":"自己","content":content,"files":files
    }}])
}

#[test]
fn plain_text_echo_still_settles_and_image_copies_do_not_block_it() {
    // 命令通道必须活到测试结束，否则提交会按「连接已关闭」失败。
    let (mut chat, _commands) = connected();
    let photo = Picture::local(include_bytes!("../../app/demo/city.png").as_slice());
    // 图片配额被旧副本占满后，纯文本仍能提交，不会被图片副本堵死。
    for _ in 0..64 {
        assert!(chat.send(Message {
            images: vec![photo.clone()],
            ..Default::default()
        }));
    }
    assert!(chat.send(Message {
        text: "还在吗".into(),
        ..Default::default()
    }));
    assert_eq!(state(&mut chat).entries.len(), 65);
    // 纯文本回显唯一命中时照旧直接结算；图片副本一个都不动。
    emit(
        &mut chat,
        1,
        "addMessage",
        json!([{"roomId":-7,"message":{
            "_id":"文字回显","senderId":1,"username":"自己","content":"还在吗"
        }}]),
    );
    let pending = state(&mut chat);
    assert_eq!(pending.entries.len(), 64);
    assert!(pending.entries.iter().all(|entry| !entry.images.is_empty()));
}

#[test]
fn image_echo_binding_is_sequential_and_settles_only_on_identical_original_bytes() {
    let (mut chat, mut commands) = connected();
    let city = Picture::local(include_bytes!("../../app/demo/city.png").as_slice());
    let lake = Picture::local(include_bytes!("../../app/demo/lake.png").as_slice());
    assert!(chat.send(Message {
        text: "看图".into(),
        images: vec![city],
        ..Default::default()
    }));
    assert!(chat.send(Message {
        text: "看图".into(),
        images: vec![lake],
        ..Default::default()
    }));
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendImageMessage { .. })
    ));
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendImageMessage { .. })
    ));
    // 正文、图片数或附件类型对不上的自消息都不绑定候选。
    emit(
        &mut chat,
        1,
        "addMessage",
        own_echo("别的正文", "看图吗", 1),
    );
    emit(&mut chat, 1, "addMessage", own_echo("多一张", "看图", 2));
    emit(
        &mut chat,
        1,
        "addMessage",
        json!([{"roomId":-7,"message":{
            "_id":"带附件","senderId":1,"username":"自己","content":"看图",
            "files":[{"type":"image/jpeg","url":"https://gchat.qpic.cn/a"},
                      {"type":"application/zip","url":"https://gchat.qpic.cn/b","name":"a.zip"}]
        }}]),
    );
    assert_eq!(bound(&mut chat), [false, false]);
    assert_eq!(state(&mut chat).unconfirmed(), 2);
    // 对得上的回显只给「可能匹配」：副本、红点与恢复路径都保留。
    emit(&mut chat, 1, "addMessage", own_echo("一致", "看图", 1));
    emit(&mut chat, 1, "addMessage", own_echo("不一致", "看图", 1));
    assert_eq!(bound(&mut chat), [true, true]);
    assert_eq!(state(&mut chat).unconfirmed(), 0);
    let (room, pending) = split(&mut chat);
    // 原图还没加载时不下结论，也不为核对额外下载。
    pending.verify(room);
    assert_eq!(pending.entries.len(), 2);
    // 原图就绪后逐张比对：字节一致才核销，不一致的保留候选交给人工。
    let city: Arc<[u8]> = Arc::from(include_bytes!("../../app/demo/city.png").as_slice());
    for message in &mut room.messages {
        match message.remote_id.as_str() {
            // 第二份副本是 lake.png，这里回 city.png 的字节制造不一致。
            "一致" | "不一致" => message.images[0].bytes = Some(city.clone()),
            _ => {}
        }
    }
    pending.verify(room);
    assert_eq!(pending.entries.len(), 1);
    assert!(matches!(pending.entries[0].echo, Echo::Differ));

    // 一张接一张：每个回显只绑定最旧一份还没候选的副本，漏发的那份继续待核实。
    let (mut chat, _commands) = connected();
    let city = Picture::local(include_bytes!("../../app/demo/city.png").as_slice());
    let lake = Picture::local(include_bytes!("../../app/demo/lake.png").as_slice());
    assert!(chat.send(Message {
        text: "看图".into(),
        images: vec![city],
        ..Default::default()
    }));
    assert!(chat.send(Message {
        text: "看图".into(),
        images: vec![lake],
        ..Default::default()
    }));
    emit(&mut chat, 1, "addMessage", own_echo("第一张", "看图", 1));
    assert_eq!(bound(&mut chat), [true, false]);
    assert_eq!(state(&mut chat).unconfirmed(), 1);
    emit(&mut chat, 1, "addMessage", own_echo("第二张", "看图", 1));
    assert_eq!(bound(&mut chat), [true, true]);
    assert_eq!(state(&mut chat).unconfirmed(), 0);
    // 重复推送已经落库的同一条回显不再改变状态。
    emit(&mut chat, 1, "addMessage", own_echo("第一张", "看图", 1));
    assert_eq!(bound(&mut chat), [true, true]);
}

#[test]
fn restored_super_face_copy_keeps_its_identity_but_typed_text_does_not_gain_one() {
    let (mut chat, _commands) = connected();
    let marker = "[QLottie: 1,311]";
    assert!(chat.send(Message {
        text: marker.into(),
        super_face: true,
        ..Default::default()
    }));
    assert!(chat.send(Message {
        text: marker.into(),
        ..Default::default()
    }));
    let (room, pending) = split(&mut chat);
    // 面板选中的副本恢复后仍是真实超级表情，重发不会退化成普通文字。
    assert!(pending.restore(0, room));
    assert_eq!(room.draft.text, marker);
    assert!(room.draft.message_parts().super_face);
    // 手打的同形文本副本恢复后只是普通文字。
    room.draft.text.clear();
    assert!(pending.restore(0, room));
    assert_eq!(room.draft.text, marker);
    assert!(!room.draft.message_parts().super_face);
}

#[test]
fn failed_raw_marker_receipt_restores_the_typed_draft_instead_of_hanging() {
    let (mut chat, mut commands) = connected();
    let marker = "[QLottie: 1,311]";
    let tracked = |commands: &mut [mpsc::UnboundedReceiver<IcaCommand>]| match commands[0]
        .try_recv()
        .expect("应提交一条 raw 待核命令")
    {
        IcaCommand::SendRawMessageTracked {
            room_id: -7,
            receipt,
            ..
        } => receipt,
        _ => panic!("手打标记必须携带本地待核回执号"),
    };
    // 手打同形标记持有回执号；没有回执号的 raw 失败只提示，不能动待核副本或空草稿。
    assert!(chat.send(Message {
        text: marker.into(),
        ..Default::default()
    }));
    let receipt = tracked(&mut commands);
    emit(
        &mut chat,
        1,
        "commandFailed",
        json!({"kind":"sendRawMessage","roomId":-7,"message":"sendRawMessage 失败"}),
    );
    assert!(chat.status.contains("原始消息发送失败"));
    assert!(!chat.status.contains("sendRawMessage 失败"));
    assert!(chat.room().draft.is_empty());
    assert_eq!(state(&mut chat).entries.len(), 1);
    assert!(!state(&mut chat).entries[0].uncertain);
    emit(
        &mut chat,
        1,
        "commandFailed",
        json!({"kind":"sendRawMessage","roomId":-7,"receipt":receipt + 1}),
    );
    assert_eq!(state(&mut chat).entries.len(), 1);
    assert!(!state(&mut chat).entries[0].uncertain);
    // 只有与本地回执号精确匹配的失败才结算这份待核副本并回填原文字草稿。
    emit(
        &mut chat,
        1,
        "commandFailed",
        json!({"kind":"sendRawMessage","roomId":-7,"receipt":receipt}),
    );
    assert_eq!(chat.room().draft.text, marker);
    assert!(!chat.room().draft.message_parts().super_face);
    assert!(state(&mut chat).entries.is_empty());

    // 多份副本同在时只标记回执号命中的那一份，不把其他文字副本一起变成结果未知。
    chat.room_mut().draft.text.clear();
    assert!(chat.send(Message {
        text: marker.into(),
        ..Default::default()
    }));
    let first = tracked(&mut commands);
    assert!(chat.send(Message {
        text: "[QLottie: 1,312]".into(),
        ..Default::default()
    }));
    let second = tracked(&mut commands);
    assert_ne!(first, second);
    emit(
        &mut chat,
        1,
        "commandFailed",
        json!({"kind":"sendRawMessage","roomId":-7,"receipt":second}),
    );
    assert!(chat.room().draft.text.is_empty());
    let pending = state(&mut chat);
    assert_eq!(pending.entries.len(), 2);
    assert_eq!(
        pending
            .entries
            .iter()
            .map(|entry| (entry.id, entry.uncertain))
            .collect::<Vec<_>>(),
        [(first, false), (second, true)]
    );
}
