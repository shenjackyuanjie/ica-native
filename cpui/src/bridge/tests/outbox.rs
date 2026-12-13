//! 只走真实适配器的内存命令通道；不加载用户数据。

use super::*;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::Chat;
use serde_json::{Value, json};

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
    let photo = Picture::local(include_bytes!("../../demo/city.png").as_slice());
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
