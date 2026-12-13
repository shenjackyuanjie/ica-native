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
