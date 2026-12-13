use crate::{App, model::Room};
use cpui::Key;
use cpui_test::{Harness, Role, Setup};

#[test]
fn narrow_navigation_keeps_drafts_and_sends_only_to_the_open_room() {
    let mut h = Harness::with(Setup::new().size(920, 640), App::default());
    let first = h.app.chat.room().name.clone();
    let second = h.app.chat.rooms[1].name.clone();
    let original_len = h.app.chat.room().messages.len();
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("待补充的草稿");

    h.resize(390, 720);
    h.click(Role::Button, "返回会话列表");
    h.click(Role::Button, &second);
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("另一个会话的回复");
    h.key(Key::Enter);
    h.settle();
    let room = h.app.chat.room();
    assert_eq!(room.name, second);
    assert_eq!(room.messages.last().unwrap().text, "另一个会话的回复");
    assert!(room.draft.text.is_empty());
    assert!(h.find(Role::Label, "另一个会话的回复").is_some());

    h.click(Role::Button, "返回会话列表");
    h.click(Role::Button, &first);
    h.resize(920, 640);
    let room = h.app.chat.room();
    assert_eq!(room.name, first);
    assert_eq!(room.messages.len(), original_len);
    assert_eq!(room.draft.text, "待补充的草稿");
}

#[test]
fn loading_older_messages_preserves_the_view_until_following_live_messages_again() {
    let mut app = App::default();
    let archive = app
        .chat
        .rooms
        .iter()
        .position(|room| room.messages.len() >= 10_000)
        .expect("演示数据中有万条变高消息的会话");
    app.chat.select(archive);
    let messages = &app.chat.room().messages;
    let first = messages[0].text.clone();
    let count = messages.len();
    let mut h = Harness::with(Setup::new().size(520, 680), app);
    h.scroll_at((240.0, 260.0), 0.0, -2_000_000.0);
    h.settle();
    let before = h.get(Role::Label, &first).rect().y;
    h.click(Role::Button, "加载更早消息");
    h.settle();
    assert!(h.app.chat.room().messages.len() > count);
    let after = h.get(Role::Label, &first).rect().y;
    assert!(
        (after - before).abs() <= 1.0,
        "前插导致正文从 {before} 跳到 {after}"
    );

    h.click(Role::Button, "回到底部");
    h.settle();
    let loaded = h.app.chat.room().messages.len();
    h.click(Role::Button, "离线演示");
    h.click(Role::MenuItem, "模拟一条来信");
    h.settle();
    let room = h.app.chat.room();
    assert_eq!(room.messages.len(), loaded + 1);
    let latest = &room.messages.last().unwrap().text;
    let (_, y) = h.get(Role::Label, latest).center();
    assert!((0.0..h.only(Role::MultilineTextInput).rect().y).contains(&y));
    assert_eq!(room.unread, 0);
}

#[test]
fn narrow_folder_edit_and_account_switch_keep_same_numbered_rooms_apart() {
    let mut app = App::default();
    let room = |id, account, remote_id, name: &str, unread| Room {
        id,
        account,
        remote_id,
        name: name.into(),
        unread,
        priority: 5,
        group: remote_id < 0,
        ..Default::default()
    };
    app.chat.rooms = vec![
        room(1, 1, 3, "写作笔记", 0),
        room(2, 1, -7, "北岸读书社", 4),
        room(3, 2, -7, "南岸读书社", 9),
    ];
    app.chat.groups.apply_server(1, vec![]);
    app.chat.groups.apply_server(2, vec![]);
    let mut h = Harness::with(Setup::new().size(390, 720), app);
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("未发草稿");
    h.click(Role::Button, "返回会话列表");
    h.click(Role::Button, "Edit");
    h.click(Role::Button, "新建分组");
    h.type_text("周末共读");
    assert!(h.find(Role::CheckBox, "南岸读书社").is_none());
    h.click(Role::CheckBox, "北岸读书社");
    h.click(Role::Button, "保存");
    h.click(Role::Button, "周末共读");
    h.settle();
    let folder = h.get(Role::Button, "周末共读").rect();
    assert!(
        h.all(Role::Label).iter().any(|label| {
            let (x, y) = label.center();
            label.name() == Some("4") && folder.contains(x, y)
        }),
        "文件夹徽标只应统计当前账号的成员未读"
    );
    assert!(h.find(Role::Button, "北岸读书社").is_some());
    assert!(h.find(Role::Button, "写作笔记").is_none());
    assert!(h.find(Role::Button, "南岸读书社").is_none());

    h.click(Role::Button, "切换账号");
    h.click(Role::MenuItem, "账号 2");
    h.settle();
    assert!(h.find(Role::Button, "周末共读").is_none());
    assert!(h.find(Role::Button, "北岸读书社").is_none());
    assert!(h.find(Role::Button, "南岸读书社").is_some());
    h.click(Role::Button, "切换账号");
    h.click(Role::MenuItem, "账号 1");
    h.click(Role::Button, "周末共读");
    h.click(Role::Button, "北岸读书社");
    assert_eq!(h.app.chat.room().id, 2);
    assert_eq!(h.app.chat.rooms[0].draft.text, "未发草稿");
    assert!(h.app.chat.rooms.iter().all(|r| r.messages.is_empty()));
}
