use super::{Action, begin_edit, dialogs, events};
use crate::App;
use crate::bridge::Bridge;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Message, Room};
use cpui::Shortcut;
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
fn edit_resend_hide_reveal_and_reactions_follow_account_isolation() {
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
        ..Default::default()
    });

    begin_edit(&mut chat, 0, 1);
    assert_eq!(chat.rooms[0].draft.text, "原文");
    chat.rooms[0].draft.text = "改后".into();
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
    h.click(Role::Button, "发送消息");
    h.frame();
    assert!(matches!(
        cmds[0].try_recv().unwrap(),
        IcaCommand::EditAndResendMessage { .. }
    ));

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
