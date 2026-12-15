//! 群资料成员数：账号/房间隔离、按需单次加载与头部回退。

use cpui_test::{Harness, Role, Setup};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::App;
use crate::bridge::Bridge;
use crate::directory::contacts;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::Chat;

fn inject(app: &mut App, account: usize, name: &str, data: Value) {
    app.chat
        .bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    cpui::doctest::update(|control| cpui::App::update(app, control));
}

/// 两个账号都有两个群和一个好友；群会话摘要避开“群聊”文案，便于定位头部标签。
fn fixture() -> (App, Vec<UnboundedReceiver<IcaCommand>>) {
    let (bridge, mut commands) = Bridge::simulated(2);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    for account in [1, 2] {
        inject(
            &mut app,
            account,
            "onlineData",
            json!([{"uin": 10 + account, "online": true}]),
        );
        inject(
            &mut app,
            account,
            "setAllRooms",
            json!([[
                {"roomId":-7,"roomName":"示例群","priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}},
                {"roomId":-8,"roomName":"另一群","priority":1,"index":1,"utime":1,"unreadCount":0,"lastMessage":{}},
                {"roomId":88,"roomName":"好友甲","priority":1,"index":2,"utime":1,"unreadCount":0,"lastMessage":{}}
            ]]),
        );
    }
    for room in &mut app.chat.rooms {
        room.subtitle = "消息预览".into();
    }
    for rx in &mut commands {
        while rx.try_recv().is_ok() {}
    }
    let selected = app
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 1 && room.remote_id == -7)
        .expect("夹具包含示例群");
    app.chat.selected = selected;
    (app, commands)
}

fn take_commands(rx: &mut UnboundedReceiver<IcaCommand>) -> Vec<IcaCommand> {
    let mut commands = Vec::new();
    while let Ok(command) = rx.try_recv() {
        commands.push(command);
    }
    commands
}

fn group_info_request(commands: &[IcaCommand]) -> Option<u64> {
    commands.iter().find_map(|command| match command {
        IcaCommand::FetchGroupInfo { request_id } => Some(*request_id),
        _ => None,
    })
}

fn count(app: &App, account: usize, remote: i64) -> Option<usize> {
    app.chat.directory.group_info.count(account, remote)
}

fn labels_named(h: &Harness<App>, name: &str) -> usize {
    h.all(Role::Label)
        .iter()
        .filter(|label| label.name() == Some(name))
        .count()
}

#[test]
fn contacts_member_counts_update_only_matching_account_and_room_and_keep_fallbacks() {
    let (mut app, mut rx) = fixture();
    contacts::fetch(&mut app.chat, 1, true).unwrap();
    let IcaCommand::FetchContacts { request_id } = rx[0].try_recv().unwrap() else {
        panic!("expected FetchContacts");
    };
    inject(
        &mut app,
        1,
        "contactsPartResponse",
        json!({
            "requestId": request_id,
            "part": "groups",
            "items": [
                {"group_id": 7, "group_name": "示例群", "member_count": 200},
                {"group_id": "8", "group_name": "另一群"}
            ]
        }),
    );
    assert_eq!(count(&app, 1, -7), Some(200));
    assert_eq!(count(&app, 1, -8), None);
    assert_eq!(count(&app, 2, -7), None);

    contacts::fetch(&mut app.chat, 2, true).unwrap();
    let IcaCommand::FetchContacts { request_id } = rx[1].try_recv().unwrap() else {
        panic!("expected FetchContacts");
    };
    inject(
        &mut app,
        2,
        "contactsPartResponse",
        json!({
            "requestId": request_id,
            "part": "groups",
            "items": [
                {"group_id": 7, "group_name": "示例群", "member_count": 300},
                {"group_id": 8, "group_name": "另一群", "member_count": 0}
            ]
        }),
    );
    assert_eq!(count(&app, 2, -7), Some(300));
    assert_eq!(count(&app, 2, -8), None);
    assert_eq!(count(&app, 1, -7), Some(200));

    // 群列表部件失败不发明数据，也不冲掉同账号上次成功的值。
    contacts::fetch(&mut app.chat, 2, true).unwrap();
    let IcaCommand::FetchContacts { request_id } = rx[1].try_recv().unwrap() else {
        panic!("expected FetchContacts");
    };
    inject(
        &mut app,
        2,
        "contactsPartFailed",
        json!({"requestId": request_id, "part": "groups"}),
    );
    assert_eq!(count(&app, 2, -7), Some(300));
    assert_eq!(count(&app, 2, -8), None);
    assert_eq!(count(&app, 1, -7), Some(200));
    assert_eq!(count(&app, 1, -8), None);
}

#[test]
fn reset_discards_counts_rejects_late_responses_and_keeps_newer_contacts_counts() {
    let (app, mut rx) = fixture();
    let mut h = Harness::with(Setup::new().size(960, 660), app);
    let old = group_info_request(&take_commands(&mut rx[0])).expect("首帧应请求群资料");
    inject(
        &mut h.app,
        1,
        "groupInfoResponse",
        json!({"requestId": old, "items": [{"group_id": 7, "group_name": "示例群", "member_count": 150}]}),
    );
    h.frame();
    assert_eq!(count(&h.app, 1, -7), Some(150));
    assert!(h.find(Role::Label, "150 名成员").is_some());
    assert_eq!(labels_named(&h, "群聊"), 1);

    inject(&mut h.app, 1, "setOffline", json!([]));
    h.frame();
    assert_eq!(count(&h.app, 1, -7), None);
    assert!(h.find(Role::Label, "150 名成员").is_none());
    assert_eq!(labels_named(&h, "群聊"), 2);

    inject(
        &mut h.app,
        1,
        "onlineData",
        json!([{"uin": 11, "online": true}]),
    );
    // 重连后、新请求发出前到达的旧账号回包也不能写回。
    inject(
        &mut h.app,
        1,
        "groupInfoResponse",
        json!({"requestId": old, "items": [{"group_id": 7, "group_name": "示例群", "member_count": 999}]}),
    );
    assert_eq!(count(&h.app, 1, -7), None);
    h.frame();
    let commands = take_commands(&mut rx[0]);
    let new = group_info_request(&commands).expect("重连后应重新请求群资料");
    assert_ne!(new, old);
    assert_eq!(
        commands
            .iter()
            .filter(|command| matches!(command, IcaCommand::FetchGroupInfo { .. }))
            .count(),
        1
    );
    inject(
        &mut h.app,
        1,
        "groupInfoResponse",
        json!({"requestId": old, "items": [{"group_id": 7, "group_name": "示例群", "member_count": 999}]}),
    );
    h.frame();
    assert_eq!(count(&h.app, 1, -7), None);
    assert!(h.find(Role::Label, "999 名成员").is_none());

    inject(
        &mut h.app,
        1,
        "groupInfoResponse",
        json!({"requestId": new, "items": [{"group_id": 7, "group_name": "示例群", "member_count": 200}]}),
    );
    h.frame();
    assert_eq!(count(&h.app, 1, -7), Some(200));
    assert!(h.find(Role::Label, "200 名成员").is_some());

    // 较早发出的群资料回包不能覆盖较新联系人回包写入的成员数。
    {
        let (app, mut rx) = fixture();
        let mut h = Harness::with(Setup::new().size(960, 660), app);
        let stale = group_info_request(&take_commands(&mut rx[0])).expect("首帧应请求群资料");

        contacts::fetch(&mut h.app.chat, 1, true).unwrap();
        let IcaCommand::FetchContacts { request_id: fresh } = rx[0].try_recv().unwrap() else {
            panic!("expected FetchContacts");
        };
        inject(
            &mut h.app,
            1,
            "contactsPartResponse",
            json!({
                "requestId": fresh,
                "part": "groups",
                "items": [{"group_id": 7, "group_name": "示例群", "member_count": 200}]
            }),
        );
        assert_eq!(count(&h.app, 1, -7), Some(200));

        inject(
            &mut h.app,
            1,
            "groupInfoResponse",
            json!({
                "requestId": stale,
                "items": [{"group_id": 7, "group_name": "示例群", "member_count": 150}]
            }),
        );
        h.frame();
        assert_eq!(
            count(&h.app, 1, -7),
            Some(200),
            "较早发出的群资料回包不能覆盖较新联系人回包写入的成员数"
        );
        assert!(h.find(Role::Label, "200 名成员").is_some());
    }
}
