use crate::App;
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};

#[test]
fn demo_image_menu_keeps_the_existing_draft_and_sends_only_the_remaining_images() {
    let mut h = Harness::with(Setup::new().size(1280, 760), App::default());
    h.click(Role::Button, "白描开发组");
    let history_len = h.app.chat.room().messages.len();
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("请看 ");
    h.type_text("@");
    h.settle();
    h.type_text("xufan");
    h.key(Key::Enter);
    h.settle();
    assert_eq!(h.app.chat.room().draft.text, "请看 @许帆 ");
    assert_eq!(h.app.chat.room().messages.len(), history_len);
    h.shortcut(Shortcut::new(Key::Up).ctrl());
    let reply_id = h.app.chat.room().reply.as_ref().unwrap().id;

    let add_images = |h: &mut Harness<App>| {
        h.click(Role::Button, "添加图片");
        h.get(Role::MenuItem, "选择本地图片…");
        h.click(Role::MenuItem, "添加三张演示图片");
        h.settle();
    };
    add_images(&mut h);
    let first_batch = h.app.chat.room().draft.message_parts().images;
    assert_eq!(first_batch.len(), 3);
    h.click(Role::Button, "预览图片 2");
    h.click(Role::Button, "移除此图");
    add_images(&mut h);
    add_images(&mut h);
    h.get(Role::Label, "8 张");
    // 跨过原来的九张边界，原文、引用和图片顺序应当完全保留。
    add_images(&mut h);
    h.get(Role::Label, "11 张");
    let room = h.app.chat.room();
    assert_eq!(room.messages.len(), history_len);
    assert_eq!(room.reply.as_ref().unwrap().id, reply_id);
    h.key(Key::Enter);
    h.settle();

    let room = h.app.chat.room();
    assert!(room.draft.is_empty());
    let [sent] = &room.messages[history_len..] else {
        panic!("应只发送一条图文消息");
    };
    assert_eq!(sent.text, "请看 @许帆 ");
    assert_eq!(sent.mentions[0].text, "@许帆");
    assert!(sent.quote.is_some());
    let bytes = |picture: &crate::model::Picture| picture.bytes.clone().unwrap();
    let expected: Vec<_> = [0, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2]
        .into_iter()
        .map(|i| bytes(&first_batch[i]))
        .collect();
    assert_eq!(sent.images.iter().map(bytes).collect::<Vec<_>>(), expected);
    assert!(sent.images.iter().all(|picture| !picture.sticker));
}
