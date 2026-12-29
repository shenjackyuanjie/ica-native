use super::*;
use cpui_test::{Harness, Role, Setup};

use crate::App;
use crate::bridge::Bridge;
use crate::chat::message_ops::share::{open_forward, open_forward_anonymous};
use crate::ica::BridgeEvent;

#[test]
fn forward_targets_only_use_source_account_and_sort_by_activity_or_remote_number() {
    let mut chat = Chat::connecting();
    let room = |id, remote_id, account, pinned, activity_ms| Room {
        id,
        remote_id,
        account,
        pinned,
        activity_ms,
        ..Default::default()
    };
    chat.rooms = vec![
        room(20, 7, 1, false, 90),
        room(40, -10, 1, true, 20),
        room(30, -9, 2, true, 100),
        room(10, 2, 1, false, 50),
    ];
    let ids = |sort| {
        targets(&chat, 1, sort)
            .into_iter()
            .map(|(_, r)| r.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(ForwardSort::Recent), [40, 20, 10]);
    assert_eq!(ids(ForwardSort::Number), [10, 20, 40]);
}

#[test]
fn forwarding_checks_total_payload_across_all_targets_before_dispatch() {
    let fixture = || {
        [
            json!({"text": "a".repeat(120)}),
            json!({"text": "b".repeat(120)}),
        ]
    };
    assert!(collect_payloads(fixture(), 1, 400).is_some());
    assert!(
        collect_payloads(fixture(), 2, 400).is_none(),
        "必须把重复目标的副本计入预算"
    );
}

#[test]
fn confirmation_dispatches_in_room_order_and_only_through_the_source_account() {
    let (bridge, mut channels) = Bridge::simulated(2);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    for account in [1, 2] {
        for (event, payload) in [
            ("onlineData", json!([{"uin":10000+account, "online":true}])),
            (
                "setAllRooms",
                json!([[
                    {"roomId":-8,"roomName":"来源","utime":2,"priority":1,"index":0,"unreadCount":0,"lastMessage":{}},
                    {"roomId":17,"roomName":"北岸读书社","utime":1,"priority":1,"index":0,"unreadCount":0,"lastMessage":{}},
                ]]),
            ),
        ] {
            app.chat
                .bridge
                .as_ref()
                .unwrap()
                .inject(BridgeEvent::from_protocol(
                    account.to_string(),
                    event,
                    payload,
                ));
            cpui::doctest::update(|control| cpui::App::update(&mut app, control));
        }
    }
    let source = app
        .chat
        .rooms
        .iter()
        .position(|r| r.account == 1 && r.remote_id == -8)
        .unwrap();
    let other = app
        .chat
        .rooms
        .iter()
        .find(|r| r.account == 2 && r.remote_id == 17)
        .unwrap()
        .id;
    app.chat.selected = source;
    app.chat.rooms[source].messages = [(30, "先发送"), (10, "后发送")]
        .into_iter()
        .map(|(id, text)| Message {
            id,
            text: text.into(),
            remote_id: format!("test-{id}"),
            sender_id: 12345,
            author: "甲".into(),
            ..Default::default()
        })
        .collect();
    let mut h = Harness::with(Setup::new().size(980, 720), app);
    h.resize(380, 680);
    for anonymous in [false, true] {
        if anonymous {
            open_forward_anonymous(&mut h.app.chat, source, vec![10, 30]);
        } else {
            open_forward(&mut h.app.chat, source, vec![10, 30], false);
        }
        h.settle();
        h.click(Role::TextInput, "搜索转发目标会话");
        h.type_text(if anonymous { "beian" } else { "bads" });
        h.settle();
        assert!(h.find(Role::CheckBox, "来源（群 8）").is_none());
        // 点击目标卡片本身，而不是只点左侧复选框；整张卡片都应切换选择状态。
        h.click(Role::Button, "选择转发目标：北岸读书社（QQ 17）");
        assert!(
            h.app.chat.rooms[source]
                .selection
                .forward
                .as_mut()
                .unwrap()
                .targets
                .insert(other)
        );
        h.click(Role::Button, "确认转发");
        h.settle();
        let forwarded = |channel: &mut tokio::sync::mpsc::UnboundedReceiver<IcaCommand>| {
            std::iter::from_fn(|| channel.try_recv().ok())
                .filter(|cmd| {
                    matches!(
                        cmd,
                        IcaCommand::SendRawMessage { .. } | IcaCommand::SendMergedForward { .. }
                    )
                })
                .collect::<Vec<_>>()
        };
        assert!(forwarded(&mut channels[1]).is_empty());
        let commands = forwarded(&mut channels[0]);
        if anonymous {
            let [
                IcaCommand::SendMergedForward {
                    nodes,
                    direct_message: true,
                    origin: None,
                    target_room_id: 17,
                },
            ] = commands.as_slice()
            else {
                panic!("只应提交一个匿名合并转发命令")
            };
            assert_eq!(
                nodes
                    .iter()
                    .map(|n| n["message"][0]["data"]["text"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                ["先发送", "后发送"]
            );
            assert!(
                nodes
                    .iter()
                    .all(|n| n["nickname"] == "匿名成员" && n.get("id").is_none())
            );
        } else {
            let [
                IcaCommand::SendRawMessage {
                    room_id: 17,
                    content: first,
                },
                IcaCommand::SendRawMessage {
                    room_id: 17,
                    content: last,
                },
            ] = commands.as_slice()
            else {
                panic!("只应按顺序提交两条逐条转发命令")
            };
            assert_eq!(first[0]["data"]["text"], "先发送");
            assert_eq!(last[0]["data"]["text"], "后发送");
        }
    }
}
