use super::*;

#[test]
fn clear_remarks_need_verified_results_and_restore_original_names() {
    let (mut app, mut rx) = fixture();
    let group = Key::of(app.chat.room());
    let friend = app.chat.open_room(1, 44, "旧好友备注".into()).unwrap();
    let friend = Key::of(&app.chat.rooms[friend]);
    let index = group.index(&app.chat).unwrap();
    app.chat.rooms[index].name = "旧群备注".into();
    while rx[0].try_recv().is_ok() {}
    contacts::fetch(&mut app.chat, 1, false).unwrap();
    let IcaCommand::FetchContacts { request_id } = rx[0].try_recv().unwrap() else {
        panic!()
    };
    inject(
        &mut app,
        1,
        "contactsPartResponse",
        json!({"requestId":request_id,"part":"friends",
        "items":[{"uin":44,"nickname":"原好友昵称","remark":"旧好友备注"}]}),
    );
    inject(
        &mut app,
        1,
        "contactsPartResponse",
        json!({"requestId":request_id,"part":"groups",
        "items":[{"group_id":7,"group_name":"原群名","group_remark":"旧群备注"}]}),
    );
    let take_write = |rx: &mut UnboundedReceiver<IcaCommand>, api: &str, id: i64| {
        let IcaCommand::SocketApiCallTracked {
            event,
            args,
            expect_ack,
            request_id,
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        assert!(expect_ack);
        assert_eq!(event, api);
        assert_eq!(args, [json!(id), json!("")]);
        request_id
    };
    let room_name =
        |app: &App, key: Key| app.chat.rooms[key.index(&app.chat).unwrap()].name.clone();
    remark::submit(&mut app.chat, friend, "").unwrap();
    let f = take_write(&mut rx[0], "setFriendRemark", 44);
    let ack = |request_id, ok| json!({"requestId":request_id,"event":"setFriendRemark","ack":[{"ok":ok}]});
    inject(&mut app, 2, "socketApiResponse", ack(f, true));
    inject(&mut app, 1, "socketApiResponse", ack(f, false));
    assert_eq!(room_name(&app, friend), "旧好友备注");
    assert!(app.chat.directory.contacts[&1].friends.rows[0].matches("旧好友备注"));
    remark::submit(&mut app.chat, friend, "").unwrap();
    let f = take_write(&mut rx[0], "setFriendRemark", 44);
    inject(&mut app, 1, "socketApiResponse", ack(f, true));
    assert_eq!(room_name(&app, friend), "原好友昵称");
    assert!(!app.chat.directory.contacts[&1].friends.rows[0].matches("旧好友备注"));

    remark::submit(&mut app.chat, group, "").unwrap();
    let g = take_write(&mut rx[0], "setGroupRemark", 7);
    inject(
        &mut app,
        1,
        "commandFailed",
        json!({"kind":"socketApiCall","event":"setGroupRemark",
        "requestId":g,"message":"setGroupRemark: ACK 等待超时"}),
    );
    let IcaCommand::FetchContacts { request_id } = rx[0].try_recv().unwrap() else {
        panic!()
    };
    let missing_field = json!({"requestId":request_id,"part":"groups",
        "items":[{"group_id":7,"group_name":"原群名"}]});
    inject(&mut app, 1, "contactsPartResponse", missing_field);
    assert_eq!(room_name(&app, group), "旧群备注");
    assert!(rx[0].try_recv().is_err(), "未确认不能自动重发备注写入");

    remark::submit(&mut app.chat, group, "").unwrap();
    let g = take_write(&mut rx[0], "setGroupRemark", 7);
    inject(
        &mut app,
        1,
        "socketApiResponse",
        json!({"requestId":g,"event":"setGroupRemark","sent":true}),
    );
    let IcaCommand::FetchContacts { request_id } = rx[0].try_recv().unwrap() else {
        panic!()
    };
    let explicit_field = json!({"requestId":request_id,"part":"groups",
        "items":[{"group_id":7,"group_name":"原群名","group_remark":""}]});
    inject(&mut app, 2, "contactsPartResponse", explicit_field.clone());
    assert_eq!(
        room_name(&app, group),
        "旧群备注",
        "发送标记及其他账号的响应均不能清空"
    );
    inject(&mut app, 1, "contactsPartResponse", explicit_field);
    assert_eq!(room_name(&app, group), "原群名");
    assert_eq!(app.chat.directory.contacts[&1].groups.rows[0].remark, "");
    assert!(rx[1].try_recv().is_err());
}

#[test]
fn common_group_lookup_checks_unopened_groups_with_per_account_budget() {
    let (mut app, mut rx) = fixture();
    let friend = app.chat.open_room(1, 41, "查找对象".into()).unwrap();
    let friend = Key::of(&app.chat.rooms[friend]);
    let count = app.chat.rooms.len();
    while rx[0].try_recv().is_ok() {}
    let mut query = common_groups::Query::start(&mut app.chat, friend);
    let IcaCommand::FetchContacts { request_id } = rx[0].try_recv().unwrap() else {
        panic!()
    };
    let groups = (7..=19)
        .map(|id| json!({"group_id":id,"group_name":format!("群 {id:02}")}))
        .collect::<Vec<_>>();
    inject(
        &mut app,
        1,
        "contactsPartResponse",
        json!({"requestId":request_id,"part":"groups","items":groups}),
    );
    query.update(&mut app.chat, friend);
    for id in 7..=18 {
        let expected = -id;
        assert!(
            matches!(rx[0].try_recv(), Ok(IcaCommand::FetchGroupMembers { room_id }) if room_id == expected)
        );
    }
    assert!(rx[0].try_recv().is_err());
    assert!(rx[1].try_recv().is_err());
    assert_eq!(member_load_slots(&app.chat, 1), 0);
    assert_eq!(member_load_slots(&app.chat, 2), MEMBER_LOAD_CONCURRENCY);
    let response = json!({"roomId":-8,"members":[{"user_id":41,"nickname":"查找对象"}]});
    inject(&mut app, 2, "groupMembersResponse", response.clone());
    query.update(&mut app.chat, friend);
    assert!(query.results().next().is_none());
    assert!(rx[0].try_recv().is_err());
    inject(&mut app, 1, "groupMembersResponse", response);
    query.update(&mut app.chat, friend);
    assert_eq!(query.results().collect::<Vec<_>>(), [(-8, "群 08")]);
    assert!(matches!(
        rx[0].try_recv(),
        Ok(IcaCommand::FetchGroupMembers { room_id: -19 })
    ));
    assert_eq!(app.chat.rooms.len(), count, "查询不创建会话");
}

#[test]
fn offline_group_panel_opens_avatar_and_renders_announcement_picture() {
    let mut app = App::default();
    let index = app
        .chat
        .rooms
        .iter()
        .position(|room| room.id == crate::directory::demo::WALK_ROOM)
        .unwrap();
    app.chat.select(index);
    let mut h = Harness::with(Setup::new().size(1024, 800), app);
    h.click(Role::Button, "群公告");
    assert!(h.find(Role::Image, "公告配图 1").is_some());
    h.click(Role::Button, "成员 0");
    assert!(h.find(Role::Button, "存头像").is_some());
    h.click(Role::Button, "查看头像大图");
    assert!(h.find(Role::Status, "已交给系统图片查看器").is_some());

    let mut picture = crate::ica::types::announcement::GroupAnnouncementImage {
        id: "synth-id".into(),
        width: None,
        height: None,
    };
    assert_eq!(
        images::announcement(&picture).unwrap().host_str(),
        Some("gdynamic.qpic.cn")
    );
    picture.id = "https://127.0.0.1/private".into();
    assert!(images::announcement(&picture).is_none());
}
