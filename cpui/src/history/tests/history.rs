use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};

use crate::model::{Chat, Message, Room};

struct Timeline(Chat);

impl App for Timeline {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        super::show(ui, &mut self.0);
    }
}

fn message(id: u64) -> Message {
    Message {
        id,
        author: "Ali".into(),
        avatar: "A".into(),
        time: "12:00".into(),
        text: format!(
            "message {id}{}",
            " · first line\nsecond line".repeat((id % 3) as usize)
        ),
        ..Default::default()
    }
}

#[test]
fn switching_rooms_keeps_the_reading_anchor_until_returning_to_latest() {
    let rooms = [1, 2].map(|id| Room {
        id,
        messages: (10..210).map(message).collect(),
        ..Default::default()
    });
    let chat = Chat {
        rooms: rooms.into(),
        ..Chat::connecting()
    };
    let mut h = Harness::with(Setup::new().size(520, 420), Timeline(chat));
    h.scroll_at((200.0, 180.0), 0.0, -920.0);
    h.settle();
    let anchor = h
        .all(Role::Label)
        .into_iter()
        .find(|label| {
            label.name().is_some_and(|s| s.starts_with("message "))
                && (30.0..300.0).contains(&label.rect().y)
        })
        .expect("屏幕内有消息正文");
    h.app.0.select(1);
    h.frame();
    assert!(h.find(Role::Label, &message(209).text).is_some());

    let room = &mut h.app.0.rooms[0];
    room.messages.splice(..0, (1..10).map(message));
    room.messages.push(message(210));
    room.unread = 1;
    h.app.0.select(0);
    h.frame();
    h.settle();
    let restored = h.get(Role::Label, anchor.name().unwrap());
    assert!((restored.rect().y - anchor.rect().y).abs() <= 1.0);
    assert_eq!(h.app.0.room().unread, 1);

    h.click(Role::Button, "1 条新消息");
    h.settle();
    assert_eq!(h.app.0.room().unread, 0);
    assert!(h.find(Role::Label, &message(210).text).is_some());
}

#[test]
fn text_menu_targets_the_chosen_message_not_the_last_one() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: (1..=3).map(message).collect(),
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(390, 540), Timeline(chat));
    let body = message(2).text;
    h.secondary_click(Role::Label, &body);
    let copied = h.click(Role::MenuItem, "复制文本");
    assert_eq!(copied.clipboard.as_deref(), Some(body.as_str()));
    h.secondary_click(Role::Label, &body);
    h.click(Role::MenuItem, "回复");
    let reply = h.app.0.room().reply.as_ref().unwrap();
    assert_eq!(reply.id, 2);
    assert!(h.app.0.focus_composer);
}
