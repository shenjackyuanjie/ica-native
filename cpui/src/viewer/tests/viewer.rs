use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};

use crate::{
    history,
    model::{Chat, Message, Room},
};

struct Preview(Chat);

impl App for Preview {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_toast_position(cpui::ToastPosition::TopCenter);
        if self.0.viewer.opened.is_none() {
            history::show(ui, &mut self.0);
        } else {
            self.0.viewer.show(ui);
        }
    }
}

impl App for super::Viewer {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.show(ui);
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
            image: Some(LAKE.to_vec()),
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

fn sync(chat: &mut Chat) {
    cpui::doctest::update(|app| chat.viewer.sync(app, &chat.rooms));
    chat.history.invalidate_images();
}

#[test]
fn replacing_or_hiding_a_photo_invalidates_the_open_window_and_thumbnail() {
    let mut h = gallery();
    let original = h.only(Role::Image).rect();
    h.click(Role::Image, "消息图片");
    let chat = &mut h.app.0;
    chat.room_mut().messages[0].image = Some(include_bytes!("../../demo/summit.png").to_vec());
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
