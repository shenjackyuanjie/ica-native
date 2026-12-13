use super::{Chat, Clock, Duration, Feed, mpsc, stories};

#[test]
fn background_wake_finishes_the_right_picture_then_delivers_until_cancelled() {
    let mut chat = Chat::default();
    let (wake, signal) = mpsc::channel();
    let mut feed = Feed {
        clock: Some(Clock::start(Duration::from_millis(10), move || {
            let _ = wake.send(());
        })),
        ..Feed::default()
    };
    let timeout = Duration::from_secs(2);
    let next = |feed: &mut Feed, chat: &mut Chat| {
        signal.recv_timeout(timeout).expect("后台必须唤醒界面");
        feed.poll(chat, || {});
    };
    let cover = |chat: &Chat| {
        !chat.rooms[0]
            .messages
            .iter()
            .find(|m| m.remote_id == stories::COVER_ID)
            .unwrap()
            .images
            .is_empty()
    };
    assert!(!cover(&chat));
    chat.load_older();
    assert!(!chat.room().has_older);
    chat.select(1);
    chat.auto_push = true;
    next(&mut feed, &mut chat);
    assert!(cover(&chat));

    let unread = chat.room().unread;
    let other = chat.rooms[2].unread;
    next(&mut feed, &mut chat);
    assert_eq!(chat.rooms[2].unread, other + 1);
    assert_eq!(chat.room().unread, unread);
    next(&mut feed, &mut chat);
    assert_eq!(chat.room().unread, unread + 1);

    // 关闭时即使还有待处理事件，也不再写入消息，后台应释放唤醒句柄。
    let other_unread = chat.rooms[3].unread;
    signal.recv_timeout(timeout).unwrap();
    chat.auto_push = false;
    feed.poll(&mut chat, || {});
    assert_eq!(
        signal.recv_timeout(timeout),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert_eq!(chat.rooms[3].unread, other_unread);
}
