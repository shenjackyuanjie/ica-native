//! 仅通过内存命令通道与合成的 Bridge 事件验证。
use super::*;
use crate::{App, bridge::Bridge};
use cpui_test::{Harness, Role, Setup};
use tokio::sync::mpsc::UnboundedReceiver;

fn inject(app: &mut App, account: usize, name: &str, data: Value) {
    app.chat
        .bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    cpui::doctest::update(|control| cpui::App::update(app, control));
}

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
            json!([{"uin":10+account,"online":true}]),
        );
        inject(
            &mut app,
            account,
            "setAllRooms",
            json!([[{"roomId":-7,"roomName":"示例群","priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}}]]),
        );
    }
    for rx in &mut commands {
        while rx.try_recv().is_ok() {}
    }
    (app, commands)
}

#[test]
fn combined_directory_rejects_wrong_account_and_stale_parts_before_opening_a_new_room() {
    let (mut app, mut rx) = fixture();
    open(&mut app.chat);
    let IcaCommand::FetchContacts { request_id: old } = rx[0].try_recv().unwrap() else {
        panic!()
    };
    contacts::fetch(&mut app.chat, 1, true).unwrap();
    let IcaCommand::FetchContacts { request_id: new } = rx[0].try_recv().unwrap() else {
        panic!()
    };
    for (account, id) in [(1, old), (2, new)] {
        inject(
            &mut app,
            account,
            "contactsPartResponse",
            json!({"requestId":id,"part":"friends","items":[{"uin":77}]}),
        );
    }
    inject(
        &mut app,
        1,
        "contactsPartFailed",
        json!({"requestId":new,"part":"groups"}),
    );
    inject(
        &mut app,
        1,
        "contactsPartResponse",
        json!({"requestId":new,"part":"friends","items":[{"user_id":"88","nickname":"新朋友","remark":"同学"},{"uin":88}]}),
    );
    let mut h = Harness::with(Setup::new().size(380, 480), app);
    h.click(Role::Button, "同学 · 88");
    let r = h.app.chat.room();
    assert_eq!((r.account, r.remote_id), (1, 88));
    assert!(matches!(
        rx[0].try_recv(),
        Ok(IcaCommand::FetchMessages(88))
    ));
    assert!(rx[1].try_recv().is_err());
}

#[test]
fn member_refresh_is_single_flight_and_confirmation_rechecks_permissions() {
    let (mut app, mut rx) = fixture();
    let index = app.chat.selected;
    let key = Key::of(app.chat.room());
    load_members(&mut app.chat, index, false).unwrap();
    load_members(&mut app.chat, index, true).unwrap();
    assert!(matches!(
        rx[0].try_recv(),
        Ok(IcaCommand::FetchGroupMembers { room_id: -7 })
    ));
    assert!(rx[0].try_recv().is_err());
    let roster = |role: &str| json!({"roomId":-7,"members":[{"user_id":11,"role":role},{"user_id":"33","nickname":"小树","card":"树木","role":"member"},{"user_id":33},{"user_id":1}]});
    inject(&mut app, 2, "groupMembersResponse", roster("owner"));
    assert!(loading(&app.chat, index) && members(&app.chat, index).is_empty());
    inject(&mut app, 1, "groupMembersResponse", roster("admin"));
    assert_eq!(members(&app.chat, index).len(), 2);
    assert_eq!(members(&app.chat, index)[1].name(), "树木");
    let pending = manage::Action::Ban(33, 600);
    load_members(&mut app.chat, index, true).unwrap();
    rx[0].try_recv().unwrap();
    inject(&mut app, 1, "groupMembersResponse", roster("member"));
    assert!(pending.run(&mut app.chat, key).is_err());
    assert!(rx[0].try_recv().is_err());
    inject(&mut app, 1, "setOffline", json!([]));
    inject(&mut app, 1, "groupMembersResponse", roster("owner"));
    assert!(members(&app.chat, index).is_empty());
}

#[test]
fn demo_member_profile_inserts_a_mention_not_a_message() {
    let mut app = App::default();
    let index = app.chat.selected;
    let before = app.chat.room().messages.len();
    load_members(&mut app.chat, index, false).unwrap();
    let target = members(&app.chat, index)
        .iter()
        .find(|m| m.id != 10001)
        .unwrap();
    let label = format!("{} · {}", target.name(), target.id);
    let expected = format!("@{}", target.name());
    open(&mut app.chat);
    let room = app.chat.room().name.clone();
    let groups = app.chat.rooms.iter().filter(|r| r.group).count();
    let mut h = Harness::with(Setup::new().size(960, 660), app);
    h.click(Role::Button, &format!("群聊 {groups}"));
    h.settle();
    h.click(Role::Button, &format!("{room}的资料"));
    h.settle();
    h.click(Role::Button, &label);
    h.settle();
    h.click(Role::Button, "@ 提及");
    h.settle();
    assert!(h.app.chat.room().draft.text.contains(&expected));
    assert_eq!(h.app.chat.room().messages.len(), before);
}
