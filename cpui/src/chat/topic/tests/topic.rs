use crate::chat::topic::collect;
use crate::model::Message;

fn message(id: u64, remote: &str, quote: Option<&str>, at: i64) -> Message {
    Message {
        id,
        remote_id: remote.into(),
        quote_id: quote.map(str::to_owned),
        timestamp_ms: at,
        sender_id: 10 + id as i64,
        author: format!("成员{id}"),
        avatar: "成".into(),
        time: "12:00".into(),
        text: format!("第 {id} 条"),
        ..Default::default()
    }
}

#[test]
fn two_replies_to_one_message_become_a_topic() {
    let messages = vec![
        message(1, "a", None, 1),
        message(2, "b", Some("a"), 2),
        message(3, "c", Some("a"), 3),
        // 只被引用一次的旁支不单独成话题。
        message(4, "d", None, 4),
        message(5, "e", Some("d"), 5),
    ];
    let topics = collect(&messages);
    assert_eq!(topics.len(), 1);
    assert_eq!(topics[0].root, Some(1));
    assert_eq!(topics[0].replies, vec![2, 3]);
    assert_eq!(topics[0].participants, 3);
}

#[test]
fn replies_to_a_reply_join_the_same_root_topic() {
    let messages = vec![
        message(1, "a", None, 1),
        message(2, "b", Some("a"), 2),
        message(3, "c", Some("b"), 3),
    ];
    let topics = collect(&messages);
    assert_eq!(topics.len(), 1);
    assert_eq!(topics[0].root, Some(1));
    assert_eq!(topics[0].replies, vec![2, 3]);
}

#[test]
fn entry_opens_the_panel_with_topic_cards() {
    use cpui_test::{Harness, Role, Setup};

    use crate::App;
    use crate::model::Room;

    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        remote_id: -7,
        name: "接龙群".into(),
        group: true,
        messages: vec![
            message(1, "a", None, 1),
            message(2, "b", Some("a"), 2),
            message(3, "c", Some("a"), 3),
        ],
        ..Room::default()
    }];
    app.chat.selected = 0;
    let mut h = Harness::with(Setup::new().size(920, 640), app);
    assert!(h.find(Role::Button, "话题 1").is_some());
    h.click(Role::Button, "话题 1");
    h.settle();
    assert!(h.find(Role::Label, "2 条回复 · 3 人参与").is_some());
}

#[test]
fn a_quote_of_an_unloaded_message_degrades_to_its_protocol_id() {
    let messages = vec![
        message(2, "b", Some("lost"), 2),
        message(3, "c", Some("b"), 3),
    ];
    let topics = collect(&messages);
    assert_eq!(topics.len(), 1);
    assert_eq!(topics[0].root, None);
    assert_eq!(topics[0].root_remote, "lost");
    assert_eq!(topics[0].replies, vec![2, 3]);
}
