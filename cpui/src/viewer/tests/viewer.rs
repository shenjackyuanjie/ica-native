use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};

use crate::{
    history,
    model::{Chat, Message, Picture, Room},
};

struct Preview(Chat);

impl App for Preview {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_toast_position(cpui::ToastPosition::TopCenter);
        if self.0.viewer.opened.is_none() {
            history::show(ui, &mut self.0);
        } else {
            self.0
                .viewer
                .show(ui, &self.0.rooms, self.0.preferences.reading());
            // 与真实窗口一致：查看器绘制完成后统一落地「在聊天中定位」。
            if std::mem::take(&mut self.0.viewer.locate) {
                super::original::locate(ui, &mut self.0);
            }
        }
    }
}

impl App for super::Viewer {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.show(ui, &[], Default::default());
    }
}

const LAKE: &[u8] = include_bytes!("../../demo/lake.png");

fn gallery() -> Harness<Preview> {
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        account: 1,
        id: 5,
        messages: vec![Message {
            id: 1,
            images: vec![Picture::local(LAKE)],
            ..Default::default()
        }],
        ..Default::default()
    });
    Harness::with(Setup::new().size(420, 320), Preview(chat))
}

#[test]
fn opening_a_thumbnail_fits_the_window_and_copies_the_original_after_zoom() {
    let mut h = gallery();
    let opened = h.click(Role::Image, "消息图片");
    assert!(
        opened
            .open_windows
            .iter()
            .any(|(window, _)| *window == super::window())
    );
    h.settle();
    let before = h.only(Role::Image).rect();
    let (w, h0) = image::load_from_memory(LAKE)
        .map(|img| (img.width(), img.height()))
        .unwrap();
    assert!(before.x >= 0.0 && before.y >= 0.0 && before.x + before.w <= 420.0);
    assert!((before.w / before.h - w as f32 / h0 as f32).abs() < 0.02);
    h.click(Role::Button, "放大");
    h.settle();
    let enlarged = h.only(Role::Image).rect();
    assert!(enlarged.h > before.h);
    let copied = h.click(Role::Button, "复制图片");
    assert_eq!(copied.clipboard_image.unwrap().size(), (w, h0));
    h.click(Role::Button, "适应窗口");
    h.settle();
    assert_eq!(h.only(Role::Image).rect(), before);
}

#[test]
fn gallery_uses_the_clicked_slot_and_skips_missing_images_in_both_directions() {
    let mut h = gallery();
    let msg = &mut h.app.0.room_mut().messages[0];
    msg.text = "Lake and mountain".into();
    msg.images.push(Picture::default());
    msg.images
        .push(Picture::local(&include_bytes!("../../demo/summit.png")[..]));
    h.frame();
    h.secondary_click(Role::Image, "消息图片 3/3");
    let copied = h.click(Role::MenuItem, "复制图片");
    let (width, height) = copied.clipboard_image.unwrap().size();
    assert!(height > width);
    h.click(Role::Image, "消息图片 3/3");
    h.settle();
    let portrait = h.only(Role::Image).rect();
    assert!(portrait.h > portrait.w);
    h.click(Role::Button, "上一张");
    h.settle();
    let landscape = h.only(Role::Image).rect();
    assert!(landscape.w > landscape.h);
    h.key(cpui::Key::Right);
    h.settle();
    assert_eq!(h.only(Role::Image).rect(), portrait);
    let chat = &mut h.app.0;
    chat.room_mut().messages[0].images.pop();
    sync(chat);
    assert!(chat.viewer.opened.is_none());
}

fn sync(chat: &mut Chat) {
    cpui::doctest::update(|app| chat.viewer.sync(app, &chat.rooms));
    chat.thumbnails.prune();
}

#[test]
fn preview_waits_for_its_original_before_enabling_copy_and_save() {
    let mut h = gallery();
    let pic = &mut h.app.0.room_mut().messages[0].images[0];
    pic.preview = pic.bytes.take();
    pic.remote = crate::media::Remote::parse("https://gchat.qpic.cn/download?fileid=demo");
    h.frame();
    h.click(Role::Image, "消息图片");
    h.settle();
    assert!(std::mem::take(&mut h.app.0.viewer.request_original));
    assert!(
        h.shortcut(cpui::Shortcut::command('c'))
            .clipboard_image
            .is_none()
    );
    assert!(h.find(Role::Button, "保存图片").is_none());
    h.app.0.room_mut().messages[0].images[0].error = Some("网络中断");
    sync(&mut h.app.0);
    h.frame();
    h.click(Role::Button, "重试原图");
    assert!(h.app.0.viewer.request_original);
    let pic = &mut h.app.0.room_mut().messages[0].images[0];
    pic.preview = None;
    pic.error = None;
    pic.bytes = Some((&include_bytes!("../../demo/summit.png")[..]).into());
    sync(&mut h.app.0);
    h.settle();
    let (w, h) = h
        .click(Role::Button, "复制图片")
        .clipboard_image
        .unwrap()
        .size();
    assert!(w < h, "复制的应是升级后的竖图，而不是横向预览");
}

#[test]
fn replacing_or_hiding_a_photo_invalidates_the_open_window_and_thumbnail() {
    let mut h = gallery();
    let original = h.only(Role::Image).rect();
    h.click(Role::Image, "消息图片");
    let chat = &mut h.app.0;
    chat.room_mut().messages[0].images =
        vec![Picture::local(&include_bytes!("../../demo/summit.png")[..])];
    sync(chat);
    assert!(chat.viewer.opened.is_none());
    h.frame();
    let updated = h.only(Role::Image).rect();
    assert!(updated.w < original.w);

    h.click(Role::Image, "消息图片");
    let chat = &mut h.app.0;
    sync(chat);
    assert!(chat.viewer.opened.is_some());
    chat.room_mut().messages[0].system = true;
    sync(chat);
    assert!(chat.viewer.opened.is_none());
    h.frame();
    assert!(h.all(Role::Image).is_empty());
}

#[test]
fn identical_photo_and_local_keys_on_another_account_cannot_keep_a_viewer_alive() {
    let mut h = gallery();
    h.click(Role::Image, "消息图片");
    let chat = &mut h.app.0;
    assert!(chat.viewer.opened.is_some());
    chat.room_mut().account = 2;
    sync(chat);
    assert!(chat.viewer.opened.is_none());
    // 关闭请求尚未生效、积压的快捷键仍送达原图窗时，也不能复制旧图。
    let mut closing = Harness::new(std::mem::take(&mut chat.viewer));
    let copied = closing.shortcut(cpui::Shortcut::command('c'));
    assert!(copied.clipboard_image.is_none());
    assert!(closing.all(Role::Image).is_empty());
}

#[test]
fn paging_stays_with_loaded_photos_in_the_original_room_and_prunes_hidden_messages() {
    let mut h = gallery();
    let mut sticker = Picture::local(LAKE);
    sticker.sticker = true;
    let room = h.app.0.room_mut();
    room.messages.push(Message {
        id: 2,
        images: vec![sticker],
        ..Message::default()
    });
    room.messages.push(Message {
        id: 3,
        images: vec![Picture::local(LAKE)],
        ..Message::default()
    });
    // 同一张图重复出现也要按消息定位，不能按 URL 或内容去重。
    h.resize(640, 1040);
    h.settle();
    let first = h.all(Role::Image)[0].rect();
    h.click_at((first.x + first.w / 2.0, first.y + first.h / 2.0));
    h.settle();
    h.get(Role::Label, "1 / 2");
    h.scroll_at((200.0, 300.0), 80.0, 0.0);
    h.scroll_at((200.0, 300.0), 55.0, 0.0);
    h.settle();
    assert_eq!(h.app.0.viewer.opened.as_ref().unwrap().origin.message, 3);
    h.app.0.room_mut().messages[0].hidden = true;
    sync(&mut h.app.0);
    h.frame();
    assert!(h.find(Role::Button, "上一张").is_none());
    assert!(h.app.0.viewer.opened.is_some());
}

#[test]
fn the_viewer_copies_only_remote_source_links() {
    let mut h = gallery();
    h.click(Role::Image, "消息图片");
    h.settle();
    // 内嵌图片没有源地址：拒绝复制，不伪造链接。
    assert!(h.click(Role::Button, "复制图片链接").clipboard.is_none());
    let url = "https://gchat.qpic.cn/download?fileid=demo";
    h.app.0.room_mut().messages[0].images[0].remote = crate::media::Remote::parse(url);
    h.frame();
    assert_eq!(
        h.click(Role::Button, "复制图片链接").clipboard.as_deref(),
        Some(url)
    );
}

#[test]
fn locating_from_the_viewer_returns_to_the_message_room_and_rejects_stale_origins() {
    let mut h = gallery();
    // 另一个会话排在前面，跳转必须按账号与会话键找回图片所属会话。
    h.app.0.rooms.insert(
        0,
        Room {
            account: 1,
            id: 9,
            ..Default::default()
        },
    );
    h.app.0.select(1);
    h.frame();
    h.click(Role::Image, "消息图片");
    h.settle();
    let origin = h.app.0.viewer.opened.as_ref().unwrap().origin;
    assert_eq!(super::locate_target(&h.app.0.rooms, origin), Some((1, 1)));
    h.app.0.select(0);
    h.frame();
    h.click(Role::Button, "在聊天中定位");
    assert_eq!(h.app.0.selected, 1);
    // 消息被隐藏或会话已关闭时不再定位，也不改动当前会话。
    h.app.0.room_mut().messages[0].hidden = true;
    assert!(super::locate_target(&h.app.0.rooms, origin).is_none());
    h.app.0.rooms.clear();
    assert!(super::locate_target(&h.app.0.rooms, origin).is_none());
}
