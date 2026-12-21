use std::time::{Duration, Instant};

use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::bridge::Bridge;
use crate::chat::message_ops::menu;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Message, Room};

struct RecallUi(Chat);

impl App for RecallUi {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        menu::show(ui, &mut self.0);
    }
}

fn message(id: u64, sender_id: i64, mine: bool) -> Message {
    Message {
        id,
        remote_id: format!("test-{id}"),
        sender_id,
        mine,
        text: format!("示例消息 {id}"),
        ..Default::default()
    }
}

// 只通过内存 Bridge 注入身份和会话快照，不启动真实连接。
fn simulated_chat(rooms: &[(usize, i64)]) -> (Chat, Vec<UnboundedReceiver<IcaCommand>>) {
    let accounts = rooms.iter().map(|&(account, _)| account).max().unwrap();
    let (bridge, commands) = Bridge::simulated(accounts);
    for account in 1..=accounts {
        let key = account.to_string();
        bridge.inject(BridgeEvent::from_protocol(
            &key,
            "onlineData",
            json!([{"uin": account + 10000, "online": true}]),
        ));
        let rows: Vec<_> = rooms
            .iter()
            .filter(|&&(owner, _)| owner == account)
            .map(|&(_, room)| {
                json!({"roomId": room, "roomName": format!("会话 {room}"), "index": 0,
                    "unreadCount": 0, "priority": 1, "utime": 1, "lastMessage": {}})
            })
            .collect();
        bridge.inject(BridgeEvent::from_protocol(
            &key,
            "setAllRooms",
            json!([rows]),
        ));
    }
    let mut chat = Chat::new(Some(bridge));
    let deadline = Instant::now() + Duration::from_secs(2);
    while !rooms.iter().all(|&(account, remote)| {
        chat.rooms
            .iter()
            .any(|r| r.account == account && r.remote_id == remote)
    }) {
        chat.bridge.as_mut().unwrap().poll(
            &mut chat.rooms,
            &mut chat.selected,
            &mut chat.status,
            &mut chat.groups,
        );
        assert!(Instant::now() < deadline, "未收到模拟会话快照");
        std::thread::sleep(Duration::from_millis(2));
    }
    (chat, commands)
}

fn room_index(chat: &Chat, account: usize, remote: i64) -> usize {
    chat.rooms
        .iter()
        .position(|r| r.account == account && r.remote_id == remote)
        .unwrap()
}

fn group_role(chat: &mut Chat, account: usize, remote: i64, role: &str) {
    let index = room_index(chat, account, remote);
    crate::directory::load_members(chat, index, true).unwrap();
    let event = BridgeEvent::from_protocol(
        account.to_string(),
        "groupMembersResponse",
        json!({"roomId": remote, "members": [
            {"user_id": account + 10000, "role": role},
            {"user_id": 20001, "role": "member"},
            {"user_id": 20002, "role": "owner"}
        ]}),
    );
    crate::directory::event(chat, account, &event);
}

fn recalls(commands: &mut UnboundedReceiver<IcaCommand>) -> Vec<(i64, String)> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            IcaCommand::DeleteMessage(message) => Some((message.room_id, message.message_id)),
            _ => None,
        })
        .collect()
}

#[test]
fn private_batch_only_requests_own_messages_and_disables_an_empty_plan() {
    let (mut chat, mut commands) = simulated_chat(&[(1, 20001)]);
    chat.selected = room_index(&chat, 1, 20001);
    chat.room_mut().messages = vec![message(1, 10001, true), message(2, 20001, false)];
    chat.room_mut().selection.ids.extend([1, 2]);
    let mut h = Harness::with(Setup::new().size(680, 480), RecallUi(chat));
    h.click(Role::Button, "批量撤回");
    h.get(Role::Label, "已选 2 条，可撤回 1 条，1 条不可撤回。");
    h.click(Role::Button, "确认批量撤回");
    assert_eq!(recalls(&mut commands[0]), [(20001, "test-1".into())]);
    assert!(h.app.0.room().messages.iter().all(|m| !m.recalled()));

    h.app.0.room_mut().selection.ids.insert(2);
    h.settle();
    h.click(Role::Button, "批量撤回");
    h.get(Role::Label, "已选 1 条，可撤回 0 条，1 条不可撤回。");
    assert!(h.get(Role::Button, "确认批量撤回").node.is_disabled());
    assert!(recalls(&mut commands[0]).is_empty());
}

#[test]
fn group_batch_rechecks_roles_and_does_not_borrow_another_rooms_or_accounts_admin() {
    let (mut chat, mut commands) = simulated_chat(&[(1, -7), (1, -8), (2, -7)]);
    chat.selected = room_index(&chat, 1, -7);
    chat.room_mut().messages = vec![
        message(1, 10001, true),
        message(2, 20001, false),
        message(3, 20002, false),
    ];
    chat.room_mut().selection.ids.extend([1, 2, 3]);
    group_role(&mut chat, 1, -8, "admin");
    group_role(&mut chat, 2, -7, "admin");
    group_role(&mut chat, 1, -7, "member");
    let mut h = Harness::with(Setup::new().size(680, 480), RecallUi(chat));
    h.click(Role::Button, "批量撤回");
    h.get(Role::Label, "已选 3 条，可撤回 1 条，2 条不可撤回。");

    group_role(&mut h.app.0, 1, -7, "admin");
    h.settle();
    h.get(Role::Label, "已选 3 条，可撤回 2 条，1 条不可撤回。");
    // 撤权后立即确认，不使用管理员时显示过的候选清单。
    group_role(&mut h.app.0, 1, -7, "member");
    h.click(Role::Button, "确认批量撤回");
    assert_eq!(recalls(&mut commands[0]), [(-7, "test-1".into())]);
    assert!(recalls(&mut commands[1]).is_empty());
}

#[test]
fn offline_batch_marks_only_eligible_messages_locally_without_remote_ids() {
    let mut chat = Chat::connecting();
    let mut own = message(1, 10001, true);
    own.remote_id.clear();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![own, message(2, 20001, false)],
        ..Default::default()
    });
    chat.room_mut().selection.ids.extend([1, 2]);
    let mut h = Harness::with(Setup::new().size(680, 480), RecallUi(chat));
    h.click(Role::Button, "批量撤回");
    h.get(Role::Label, "离线演示：只在本地撤回可操作的消息。");
    h.click(Role::Button, "确认批量撤回");
    assert!(h.app.0.room().messages[0].recalled());
    assert!(!h.app.0.room().messages[1].recalled());
}
