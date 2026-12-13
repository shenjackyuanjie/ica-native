use crate::App;
use crate::model::Room;
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};

#[test]
fn opening_filtered_result_keeps_its_draft_unsent() {
    let mut app = App::default();
    let room = |id, name: &str, unread| Room {
        id,
        name: name.into(),
        unread,
        ..Room::default()
    };
    app.chat.rooms = vec![
        room(1, "阅读组 A", 0),
        room(2, "散步社", 1),
        room(3, "阅读组 B", 2),
    ];
    app.chat.rooms[2].draft.text = "修改后再发".into();
    let mut h = Harness::with(Setup::new().size(920, 600), app);
    h.click(Role::Button, "未读");
    h.shortcut(Shortcut::command('k'));
    h.type_text("阅读组");
    assert!(h.find(Role::Button, "阅读组 A").is_none());
    assert!(h.find(Role::Button, "散步社").is_none());
    h.key(Key::Enter);
    h.settle();
    let selected = h.app.chat.room();
    assert_eq!(selected.id, 3);
    assert_eq!(selected.draft.text, "修改后再发");
    assert!(selected.messages.is_empty());
}

#[test]
fn room_menu_and_keyboard_respect_the_open_account_and_hidden_rooms() {
    let mut app = App::default();
    let room = |id, account, name: &str| Room {
        id,
        account,
        name: name.into(),
        remote_id: id,
        priority: 3,
        ..Room::default()
    };
    app.chat.rooms = vec![
        room(1, 1, "相册"),
        room(2, 2, "别的账号"),
        room(3, 1, "工作"),
        room(4, 1, "读书"),
    ];
    let mut h = Harness::with(Setup::new().size(930, 680), app);
    h.secondary_click(Role::Button, "工作");
    h.click(Role::MenuItem, "隐藏会话");
    h.settle();
    assert!(h.find(Role::Button, "工作").is_none());
    h.shortcut(Shortcut::new(Key::Tab).ctrl());
    assert_eq!(h.app.chat.room().name, "读书");
    h.click(Role::Button, "会话选项");
    h.click(Role::MenuItem, "标为未读");
    h.settle();
    assert_eq!(h.app.chat.room().unread, 1);
    h.shortcut(Shortcut::new(Key::Up).alt());
    assert_eq!(h.app.chat.room().name, "相册");
    h.click(Role::Button, "已隐藏会话");
    h.secondary_click(Role::Button, "工作");
    h.click(Role::MenuItem, "恢复会话");
    h.settle();
    assert!(h.find(Role::Button, "相册").is_some());
    assert!(h.find(Role::Button, "工作").is_some());
    assert!(h.find(Role::Button, "别的账号").is_none());
}

#[test]
fn removal_rechecks_identity_and_draft_after_confirmation() {
    let mut app = App::default();
    app.chat.rooms = vec![
        Room {
            id: 1,
            name: "保留".into(),
            ..Room::default()
        },
        Room {
            id: 2,
            name: "旧会话".into(),
            ..Room::default()
        },
    ];
    let mut h = Harness::with(Setup::new().size(960, 660), app);
    h.secondary_click(Role::Button, "旧会话");
    h.click(Role::MenuItem, "移除会话");
    h.app.chat.rooms.swap(0, 1);
    h.app.chat.selected = 1;
    h.app.chat.rooms[0].draft.text = "恢复中的草稿".into();
    h.click(Role::Button, "确认移除");
    assert_eq!(h.app.chat.rooms.len(), 2);
    assert_eq!(h.app.chat.rooms[0].draft.text, "恢复中的草稿");
    h.app.chat.rooms[0].draft.text.clear();
    h.secondary_click(Role::Button, "旧会话");
    h.click(Role::MenuItem, "移除会话");
    h.click(Role::Button, "确认移除");
    assert_eq!(h.app.chat.rooms.len(), 1);
    assert_eq!(h.app.chat.room().name, "保留");
}
