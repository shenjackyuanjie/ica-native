use crate::App;
use crate::app::demo::images::Sample;
use cpui_test::{Harness, Role, Setup};

#[test]
fn offline_chat_quote_opens_the_first_source_picture_and_locates_the_original() {
    // 用 Demo 的真实房间和主窗口；不加载用户配置或替换会话。
    let mut h = Harness::with(Setup::new().size(1000, 760), App::default());
    h.click(Role::Button, "普通消息演练场");
    h.settle();
    h.get(Role::Button, "话题 1");
    let thumbnail = h
        .all(Role::Image)
        .iter()
        .filter(|node| node.name() == Some("引用图片"))
        .map(|node| node.rect())
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("最近的图组回复应复用原消息的缩略图");
    let frame = h.click_at((
        thumbnail.x + thumbnail.w / 2.0,
        thumbnail.y + thumbnail.h / 2.0,
    ));
    let (window, image) = h.app.chat.viewer.latest().unwrap();
    assert!(
        frame
            .open_windows
            .iter()
            .any(|(opened, _)| *opened == window)
    );
    let opened = image.opened.as_ref().unwrap();
    let room = h.app.chat.room();
    let source = room
        .messages
        .iter()
        .find(|m| m.text.starts_with("桥图前😀"))
        .unwrap();
    assert_eq!(
        (opened.origin.room, opened.origin.message, opened.slot),
        (room.id, source.id, 0)
    );
    assert!(
        h.find(Role::Label, "桥图前😀").is_none(),
        "点图不能同时定位原消息"
    );

    h.click(
        Role::Label,
        "桥图前😀桥图后，湖图接在这里。湖图后，两张都放进索引。",
    );
    h.settle();
    let before = h.get(Role::Label, "桥图前😀").rect().y;
    let bridge = h.get(Role::Image, "消息图片 1/2").rect().y;
    let middle = h.get(Role::Label, "桥图后，湖图接在这里。").rect().y;
    let lake = h.get(Role::Image, "消息图片 2/2").rect().y;
    let after = h.get(Role::Label, "湖图后，两张都放进索引。").rect().y;
    assert!(before < bridge && bridge < middle && middle < lake && lake < after);
}

#[test]
fn demo_picture_plus_one_loads_both_originals_before_locally_repeating() {
    let mut h = Harness::with(Setup::new().size(1000, 760), App::default());
    h.click(Role::Button, "普通消息演练场");
    h.settle();
    let count = h.app.chat.room().messages.len();
    let source = h.app.chat.room().messages.last().unwrap();
    assert!(
        source
            .images
            .iter()
            .all(|p| p.bytes.is_none() && p.preview.is_some())
    );
    h.secondary_click(Role::Image, "消息图片 1/2");
    h.click(Role::MenuItem, "+1");
    assert_eq!(h.app.chat.room().messages.len(), count);
    crate::chat::message_ops::poll_repeats(&mut h.app.chat);
    crate::chat::message_ops::poll_repeats(&mut h.app.chat);
    let room = h.app.chat.room();
    assert_eq!(room.messages.len(), count + 1);
    let repeat = room.messages.last().unwrap();
    assert!(repeat.mine && repeat.text.is_empty());
    for (picture, sample) in repeat
        .images
        .iter()
        .zip([Sample::RepeatBridge, Sample::RepeatLake])
    {
        assert_eq!(picture.bytes.as_deref(), Some(sample.original()));
        assert!(picture.preview.is_none() && picture.remote.is_none());
    }
}
