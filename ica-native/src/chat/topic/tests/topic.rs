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
fn replies_to_a_message_and_its_replies_form_one_topic() {
    let messages = vec![
        message(1, "a", None, 1),
        message(2, "b", Some("a"), 2),
        message(3, "c", Some("a"), 3),
        // 回复的回复仍归到同一根；只被引用一次的旁支不单独成话题。
        message(4, "d", Some("b"), 4),
        message(5, "e", None, 5),
        message(6, "f", Some("e"), 6),
    ];
    let topics = collect(&messages);
    assert_eq!(topics.len(), 1);
    assert_eq!(topics[0].root, Some(1));
    assert_eq!(topics[0].replies, vec![2, 3, 4]);
    assert_eq!(topics[0].participants, 4);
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
