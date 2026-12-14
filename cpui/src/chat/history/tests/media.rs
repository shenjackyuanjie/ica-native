use std::io::Cursor;

use cpui::{App, Ui};
use cpui_test::{Harness, Role, Setup};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

use crate::model::{Chat, Message, Picture, Room};

struct Timeline(Chat);

impl App for Timeline {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        crate::preferences::sync(ui, &mut self.0);
        crate::chat::history::show(ui, &mut self.0);
    }
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
        width,
        height,
        Rgba([0x40, 0x80, 0xc0, 0xff]),
    ));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// 单张远程图加载前保持占位槽；预览或原图到位后，槽位随真实比例收缩，不再把竖图挤在
/// 4:3 灰框里。多图仍由固定的网格槽位对齐，由已有重试图测试覆盖。
#[test]
fn single_remote_image_tile_follows_the_loaded_aspect_ratio() {
    let remote = crate::media::Remote::parse(
        "https://multimedia.nt.qq.com.cn/download?appid=1407&fileid=demo&rkey=old",
    )
    .unwrap();
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 1,
        messages: vec![Message {
            id: 1,
            author: "Ali".into(),
            avatar: "A".into(),
            time: "12:00".into(),
            text: "wide to tall".into(),
            images: vec![Picture {
                remote: Some(remote),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(520, 500), Timeline(chat));
    assert!(h.find(Role::Button, "加载图片").is_some());
    assert!(h.find(Role::Image, "消息图片").is_none());
    let placeholder_caption = h.get(Role::Label, "wide to tall").rect().y;

    // 远程预览到位：3:1 横图高度缩到宽度上限以内，而不是停在固定 240 高的槽。
    h.app.0.room_mut().messages[0].images[0].preview = Some(png(600, 200).into());
    h.frame();
    let wide = h.get(Role::Image, "消息图片");
    let wide_rect = wide.rect();
    assert!(
        (wide_rect.w / wide_rect.h - 3.0).abs() < 0.05,
        "{wide_rect:?}"
    );
    assert!(wide_rect.w >= 300.0 && wide_rect.h < 140.0, "{wide_rect:?}");
    assert!(h.get(Role::Label, "wide to tall").rect().y < placeholder_caption - 80.0);

    // 远程原图到位：这里用 1:4 竖图验证槽宽随图收缩，图片贴左而不是居中悬在宽灰框里。
    h.app.0.room_mut().messages[0].images[0].bytes = Some(png(200, 800).into());
    h.frame();
    let tall = h.get(Role::Image, "消息图片");
    let tall_rect = tall.rect();
    assert!(
        (tall_rect.w / tall_rect.h - 0.25).abs() < 0.02,
        "{tall_rect:?}"
    );
    assert!(tall_rect.h > 235.0 && tall_rect.h <= 240.0, "{tall_rect:?}");
    assert!(tall_rect.w < 80.0, "{tall_rect:?}");
    let caption = h.get(Role::Label, "wide to tall").rect();
    assert!(
        (tall_rect.x - caption.x).abs() < 2.0,
        "{tall_rect:?} {caption:?}"
    );
    assert!(
        caption.y > placeholder_caption + 20.0,
        "{caption:?} {placeholder_caption}"
    );
}
