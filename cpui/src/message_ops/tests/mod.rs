use crate::App;
use crate::model::{Chat, Message, Room};
use cpui_test::{Harness, Role, Setup};

#[test]
fn copy_rechecks_visible_messages_in_room_order_and_cancel_preserves_drafts() {
    let mut chat = Chat::connecting();
    for id in [1, 2] {
        chat.rooms.push(Room {
            id,
            name: format!("会话 {id}"),
            group: true,
            messages: (1..=3)
                .map(|n| Message {
                    id: n,
                    author: "甲".into(),
                    time: format!("10:0{n}"),
                    text: format!("会话 {id} 消息 {n}"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
    }
    chat.room_mut().draft.text = "稍后继续".into();
    let mut h = Harness::with(
        Setup::new().size(980, 720),
        App {
            chat,
            ..Default::default()
        },
    );
    h.secondary_click(Role::Label, "会话 1 消息 3");
    h.click(Role::MenuItem, "多选");
    h.settle();
    h.click(Role::CheckBox, "选择消息：甲 10:01");
    h.click(Role::CheckBox, "选择消息：甲 10:02");
    h.click(Role::Button, "会话 2");
    assert!(h.find(Role::Button, "复制所选").is_none());
    h.click(Role::Button, "会话 1");
    h.app.chat.room_mut().messages[1].system = true;
    h.resize(380, 680);
    h.settle();
    let copied = h.click(Role::Button, "复制所选");
    assert_eq!(
        copied.clipboard.as_deref(),
        Some("甲 10:01\n会话 1 消息 1\n\n甲 10:03\n会话 1 消息 3")
    );
    h.settle();
    h.secondary_click(Role::Label, "会话 1 消息 1");
    h.click(Role::MenuItem, "多选");
    h.settle();
    assert!(h.click(Role::Button, "取消多选").clipboard.is_none());
    h.settle();
    assert!(!h.app.chat.room().selection.active());
    h.get(Role::MultilineTextInput, "消息输入框");
    assert_eq!(h.app.chat.room().draft.text, "稍后继续");
}
