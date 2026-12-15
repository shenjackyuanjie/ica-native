//! 仅通过内存命令通道与合成的 Bridge 事件验证。
mod group_files;
mod group_info;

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
fn header_opens_group_notices_only_for_the_active_account_in_both_widths() {
    for width in [1100, 400] {
        let (app, mut commands) = fixture();
        let mut h = Harness::with(Setup::new().size(width, 680), app);
        assert!(matches!(
            commands[0].try_recv(),
            Ok(IcaCommand::FetchGroupInfo { .. })
        ));
        if width == 400 {
            h.click(Role::Button, "会话选项");
            h.click(Role::MenuItem, "群公告");
        } else {
            h.click(Role::Button, "群公告");
        }
        assert!(matches!(
            commands[0].try_recv(),
            Ok(IcaCommand::FetchGroupAnnouncements { room_id: -7, .. })
        ));
        assert!(commands[1].try_recv().is_err());
    }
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

#[test]
fn member_card_shows_identity_first_and_keeps_moderation_collapsed_until_opened() {
    let (mut app, mut rx) = fixture();
    let index = app.chat.selected;
    load_members(&mut app.chat, index, false).unwrap();
    rx[0].try_recv().unwrap();
    inject(
        &mut app,
        1,
        "groupMembersResponse",
        json!({
            "roomId": -7,
            "members": [
                {"user_id": 11, "nickname": "我自己", "role": "admin"},
                {"user_id": 33, "nickname": "小树", "card": "树木", "level": "LV9", "role": "member"}
            ]
        }),
    );
    open(&mut app.chat);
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
            "items": [{"group_id": 7, "group_name": "示例群"}]
        }),
    );
    // 连接态下界面每帧都要求重绘，按时间推进而不是等静止。
    let wait = std::time::Duration::from_millis(400);
    let mut h = Harness::with(Setup::new().size(960, 660), app);
    h.click(Role::Button, "群聊 1");
    h.advance(wait);
    h.click(Role::Button, "示例群的资料");
    h.advance(wait);
    h.click(Role::Button, "树木 · 33");
    h.advance(wait);
    // 身份信息先读到，管理动作默认不展开。
    assert!(h.find(Role::Label, "QQ 号 33").is_some());
    assert!(h.find(Role::Label, "等级 LV9").is_some());
    assert!(h.find(Role::Button, "群管理").is_some());
    assert!(h.find(Role::Button, "移出群聊").is_none());
    // 窄窗下按钮换行，不越过窗口右缘。
    let width = 420.0;
    h.resize(width, 560.0);
    h.advance(wait);
    for button in h.all(Role::Button) {
        let rect = button.rect();
        assert!(rect.w > 0.0, "按钮 {:?} 宽度为 0", button.name());
        assert!(
            rect.x + rect.w <= width,
            "按钮 {:?} 溢出窗口",
            button.name()
        );
    }
    // 回到宽窗再展开管理：窄窗下这块在滚动区之外，点不到。
    h.resize(960.0, 660.0);
    h.advance(wait);
    h.click(Role::Button, "群管理");
    h.advance(wait);
    assert!(h.find(Role::Button, "禁言 10 分钟").is_some());
    h.click(Role::Button, "移出并拒加");
    h.advance(wait);
    assert!(h.find(Role::Button, "确认操作").is_some());
}

#[test]
fn group_moderation_and_dismiss_enforce_role_hierarchy_and_account_isolation() {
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
