use super::ARCHIVE;
use crate::model::{Chat, Message};

#[test]
fn paged_history_keeps_the_same_anchor_and_local_reply() {
    let mut chat = Chat::default();
    chat.select(
        chat.rooms
            .iter()
            .position(|room| room.id == ARCHIVE)
            .unwrap(),
    );
    let before = chat.room().messages.len();
    let anchor = chat.room().messages[0].id;
    chat.load_older();
    let page = chat.room().messages.len() - before;
    assert!(page > 0);
    let original = chat.room().messages.last().cloned().unwrap();
    chat.room_mut().reply = Some(original.clone());
    assert!(chat.send(Message {
        text: "把这一页留给我吧。".into(),
        ..Message::default()
    }));
    chat.simulate();
    chat.load_older();

    let messages = &chat.room().messages;
    assert_eq!(messages[2 * page].id, anchor);
    assert!(
        messages
            .windows(2)
            .all(|pair| pair[0].id < pair[1].id && pair[0].timestamp_ms <= pair[1].timestamp_ms)
    );
    let sent = &messages[messages.len() - 2];
    assert!(sent.mine && sent.quote.is_some());
    assert_eq!(sent.quote_author.as_deref(), Some(original.author.as_str()));
    assert!(!messages.last().unwrap().mine);
}
