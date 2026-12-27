//! 仅通过内存命令通道与合成的 Bridge 事件验证。
mod demo;
mod group_files;
mod group_info;
mod profile_parity;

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
    assert!(matches!(
        rx[0].try_recv(),
        Ok(IcaCommand::FetchGroupInfo { .. })
    ));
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
fn group_moderation_and_dismiss_enforce_role_hierarchy_and_account_isolation() {
    // 静音边界与角色权限矩阵：越权的管理员操作都必须在提交前被拒绝。
    let role_member = |user_id: i64, role: &str| -> GroupMember {
        serde_json::from_value(json!({
            "user_id": user_id,
            "nickname": user_id.to_string(),
            "role": role,
            "shutup_time": 100,
        }))
        .unwrap()
    };
    let owner = role_member(1, "owner");
    let admin = role_member(2, "admin");
    let regular = role_member(3, "member");
    assert!(regular.is_muted_at(99));
    assert!(!regular.is_muted_at(100));
    assert_eq!(regular.remaining_mute_seconds_at(98), 2);
    assert!(GroupMember::moderation_denial_reason(Some(&owner), &admin, 1).is_none());
    assert!(GroupMember::moderation_denial_reason(Some(&admin), &regular, 2).is_none());
    assert!(GroupMember::moderation_denial_reason(Some(&admin), &owner, 2).is_some());
    assert!(GroupMember::moderation_denial_reason(Some(&regular), &admin, 3).is_some());
    assert!(GroupMember::moderation_denial_reason(Some(&owner), &owner, 1).is_some());

    let (mut app, mut rx) = fixture();
    let index = app.chat.selected;
    let key = Key::of(app.chat.room());
    let send_roster = |app: &mut App, rx: &mut UnboundedReceiver<IcaCommand>, my_role: &str| {
        load_members(&mut app.chat, index, true).unwrap();
        rx.try_recv().unwrap();
        inject(
            app,
            1,
            "groupMembersResponse",
            json!({
                "roomId": -7,
                "members": [
                    {"user_id": 11, "nickname": "我自己", "role": my_role},
                    {"user_id": 33, "nickname": "目标成员", "role": "member"}
                ]
            }),
        );
    };

    send_roster(&mut app, &mut rx[0], "member");
    assert!(
        manage::Action::WholeBan(true)
            .run(&mut app.chat, key)
            .is_err()
    );
    assert!(
        manage::Action::Kick(33, false)
            .run(&mut app.chat, key)
            .is_err()
    );
    assert!(manage::Action::Leave(true).run(&mut app.chat, key).is_err());
    assert!(rx[0].try_recv().is_err());

    send_roster(&mut app, &mut rx[0], "admin");
    manage::Action::WholeBan(true)
        .run(&mut app.chat, key)
        .unwrap();
    assert!(matches!(
        rx[0].try_recv(),
        Ok(IcaCommand::SetGroupBan {
            room_id: -7,
            target_id: 0,
            duration: 1
        })
    ));
    manage::Action::Kick(33, true)
        .run(&mut app.chat, key)
        .unwrap();
    match rx[0].try_recv().unwrap() {
        IcaCommand::SocketApiCall {
            event,
            args,
            expect_ack,
        } => {
            assert_eq!(event, "setGroupKick");
            assert_eq!(args, vec![json!(7), json!(33), json!(true)]);
            assert!(expect_ack);
        }
        other => panic!("unexpected command: {other:?}"),
    }
    assert!(manage::Action::Leave(true).run(&mut app.chat, key).is_err());

    send_roster(&mut app, &mut rx[0], "owner");
    manage::Action::Leave(true).run(&mut app.chat, key).unwrap();
    match rx[0].try_recv().unwrap() {
        IcaCommand::SocketApiCall {
            event,
            args,
            expect_ack,
        } => {
            assert_eq!(event, "setGroupLeave");
            assert_eq!(args, vec![json!(7), json!(true)]);
            assert!(expect_ack);
        }
        other => panic!("unexpected command: {other:?}"),
    }
    assert!(rx[1].try_recv().is_err());
}

#[test]
fn mute_confirmation_uses_readable_duration_units() {
    assert_eq!(
        manage::Action::Ban(33, 60).question(),
        "确认将该成员禁言 1 分钟？"
    );
    assert_eq!(
        manage::Action::Ban(33, 29 * 24 * 60 * 60 + 23 * 60 * 60 + 59 * 60).question(),
        "确认将该成员禁言 29 天 23 小时 59 分钟？"
    );
}

#[test]
fn group_extras_handle_essence_honor_files_errors_and_csv_export_safety() {
    let (mut app, mut rx) = fixture();
    let index = app.chat.selected;
    let key = Key::of(app.chat.room());

    files::fetch_files(&mut app.chat, key);
    match rx[0].try_recv().unwrap() {
        IcaCommand::FileManagerCall {
            gin,
            event,
            args,
            expect_ack,
        } => {
            assert_eq!((gin, event.as_str(), expect_ack), (7, "ls", true));
            assert_eq!(args, vec![json!("/"), json!(0)]);
        }
        other => panic!("unexpected command: {other:?}"),
    }
    assert!(app.chat.directory.extras.files[&key].loading);
    inject(
        &mut app,
        1,
        "fileManagerResponse",
        json!({"gin": 7, "event": "download", "ack": [{"name": "权限不足(403)", "url": "error"}]}),
    );
    let file_state = &app.chat.directory.extras.files[&key];
    assert!(file_state.last_download_url.is_none());
    assert!(
        file_state
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("权限不足(403)"))
    );
    inject(
        &mut app,
        1,
        "commandFailed",
        json!({"kind": "fileManagerCall", "gin": 7, "message": "连接超时"}),
    );
    assert!(!app.chat.directory.extras.files[&key].loading);

    essence::fetch_essence(&mut app.chat, key, 1);
    let _ = rx[0].try_recv().unwrap();
    assert!(app.chat.directory.extras.essence[&key].loading);
    inject(
        &mut app,
        1,
        "commandFailed",
        json!({"kind": "socketApiCall", "event": "getGroupEssenceMessages", "message": "网络错误"}),
    );
    assert!(!app.chat.directory.extras.essence[&key].loading);

    assert!(essence::set_essence(
        &mut app.chat,
        index,
        "msg-raw-1",
        true
    ));
    let _ = rx[0].try_recv().unwrap();
    inject(
        &mut app,
        1,
        "socketApiResponse",
        json!({"event": "setGroupEssence", "ack": [{"ok": true}]}),
    );
    match rx[0].try_recv().unwrap() {
        IcaCommand::SocketApiCall { event, args, .. } => {
            assert_eq!(event, "getGroupEssenceMessages");
            assert_eq!(args, vec![json!(7), json!(1), json!(20)]);
        }
        other => panic!("expected essence refresh, got: {other:?}"),
    }
    inject(
        &mut app,
        1,
        "socketApiResponse",
        json!({
            "event": "getGroupEssenceMessages",
            "ack": [{
                "ok": true,
                "isEnd": false,
                "messages": [{
                    "message_seq": 9001,
                    "sender_name": "测试员",
                    "sender_id": 42,
                    "segments": [{"type": "text", "data": {"text": "精华内容"}}, {"type": "image"}]
                }]
            }]
        }),
    );
    let ess = &app.chat.directory.extras.essence[&key];
    assert!(!ess.is_end);
    assert_eq!(ess.items.len(), 1);
    assert_eq!(ess.items[0].msg_seq, Some(9001));
    assert_eq!(ess.items[0].content, "精华内容[图片]");

    let tmp_dir = std::env::temp_dir().join(format!("ica-dir-export-{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let csv_path = tmp_dir.join("contacts.csv");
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
            "part": "friends",
            "items": [{"uin": 10002, "nick": "+1+1", "remark": "@admin, \"quoted\""}]
        }),
    );
    let rows = &app.chat.directory.contacts[&1].friends.rows;
    export::export_contacts_to(&csv_path, rows, false).unwrap();
    let csv = std::fs::read_to_string(&csv_path).unwrap();
    assert!(csv.contains("'+1+1"));
    assert!(csv.contains("\"'@admin, \"\"quoted\"\"\""));
    let members_csv = tmp_dir.join("members.csv");
    let dangerous_member = Member::parse(&json!({"user_id": 10003, "nickname": "=CMD()"})).unwrap();
    export::export_members_to(&members_csv, &[dangerous_member]).unwrap();
    assert!(
        std::fs::read_to_string(&members_csv)
            .unwrap()
            .contains("'=CMD()")
    );
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
