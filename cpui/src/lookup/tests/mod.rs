use crate::App;
use crate::model::{Chat, Message, Room};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};

#[test]
fn search_locates_loaded_messages_across_resizes_without_sending_the_draft() {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 7,
        name: "读书会".into(),
        has_older: true,
        messages: (1..=200)
            .map(|id| Message {
                id,
                text: if id == 15 {
                    "ABC 早期记录".into()
                } else {
                    format!("消息 {id}")
                },
                file: (id == 130).then(|| "abc.txt".into()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    });
    chat.room_mut().draft.text = "留在草稿".into();
    let mut h = Harness::with(
        Setup::new().size(1080, 700),
        App {
            chat,
            ..Default::default()
        },
    );
    h.shortcut(Shortcut::command('f'));
    h.type_text("abc");
    h.settle();
    let visible = |h: &Harness<App>, label: &str| {
        let (_, y) = h.get(Role::Label, label).center();
        assert!(
            (h.get(Role::Button, "下一条匹配").center().1
                ..h.only(Role::MultilineTextInput).rect().y)
                .contains(&y)
        );
    };
    visible(&h, "abc.txt");
    h.key(Key::Enter);
    h.settle();
    visible(&h, "ABC 早期记录");

    h.resize(380, 620);
    h.click(Role::Button, "下一条匹配");
    h.settle();
    visible(&h, "abc.txt");
    h.click(Role::Button, "上一条匹配");
    h.settle();
    visible(&h, "ABC 早期记录");
    h.click(Role::Button, "关闭搜索");
    h.settle();
    assert!(h.find(Role::Button, "下一条匹配").is_none());
    assert_eq!(h.app.chat.room().messages.len(), 200);
    assert_eq!(h.app.chat.room().draft.text, "留在草稿");
}

#[test]
fn search_does_not_follow_duplicate_message_ids_across_rooms_or_survive_redaction() {
    let mut chat = Chat::connecting();
    for id in [1, 2] {
        chat.rooms.push(Room {
            id,
            name: format!("会话 {id}"),
            messages: vec![Message {
                id: 10,
                text: "候选记录".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    let mut h = Harness::with(
        Setup::new().size(920, 640),
        App {
            chat,
            ..Default::default()
        },
    );
    h.click(Role::Button, "搜索聊天记录");
    h.type_text("候选");
    h.settle();
    h.get(Role::Label, "1 / 1");
    h.click(Role::Button, "会话 2");
    h.settle();
    assert!(h.find(Role::Button, "下一条匹配").is_none());

    let room = &mut h.app.chat.rooms[0];
    room.messages[0].system = true;
    room.messages[0].text = "消息已隐藏".into();
    room.lookup.invalidate();
    h.click(Role::Button, "会话 1");
    h.settle();
    h.get(Role::Label, "无匹配");
}
