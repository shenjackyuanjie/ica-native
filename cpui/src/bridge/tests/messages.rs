//! 发送副本压图：只验证长边与编码结果，不动调用方语义。

use super::{ImageQuality, command, send_copy};
use crate::ica::IcaCommand;
use crate::model::{Message, Room};
use image::ImageFormat;
use serde_json::json;

fn jpeg_photo(width: u32, height: u32) -> Vec<u8> {
    let mut image = image::RgbImage::new(width, height);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgb([(x % 251) as u8, (y % 241) as u8, 128]);
    }
    let mut bytes = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Jpeg)
        .unwrap();
    bytes
}

#[test]
fn send_copy_caps_long_edge_and_preserves_alpha_within_limit() {
    let source = jpeg_photo(4_000, 1_000);
    let (mime, standard) = send_copy(&source, ImageFormat::Jpeg, ImageQuality::Standard).unwrap();
    assert_eq!(mime, "image/jpeg");
    let decoded = image::load_from_memory(&standard).unwrap();
    assert_eq!(decoded.width().max(decoded.height()), 1_280);
    assert!(standard.len() < source.len());

    let (_, high) = send_copy(&source, ImageFormat::Jpeg, ImageQuality::High).unwrap();
    let decoded = image::load_from_memory(&high).unwrap();
    assert_eq!(decoded.width().max(decoded.height()), 2_048);
    // 高质量档留更多细节，体积必须大于标准档。
    assert!(high.len() > standard.len());

    // 未超边的透明 PNG 也必须保留 alpha，不能在转码时被拍平。
    let mut image = image::RgbaImage::new(600, 400);
    for (x, _, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgba([(x % 256) as u8, 40, 200, 128]);
    }
    let mut transparent = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut transparent),
            ImageFormat::Png,
        )
        .unwrap();
    let (mime, copy) = send_copy(&transparent, ImageFormat::Png, ImageQuality::Standard).unwrap();
    assert_eq!(mime, "image/png");
    let decoded = image::load_from_memory(&copy).unwrap();
    assert!(decoded.color().has_alpha());
    assert_eq!((decoded.width(), decoded.height()), (600, 400));
}

#[test]
fn super_face_selection_and_typed_marker_choose_distinct_send_chains_while_keeping_quotes() {
    let room = Room::default();
    // 表情面板选中：真实 QLottie 文本照常走文本 SendMessage，由 Bridge 还原成表情元素。
    let chosen = Message {
        text: "[QLottie: 13,114,3]".into(),
        super_face: true,
        ..Default::default()
    };
    let Ok(IcaCommand::SendMessage(outgoing)) = command(&room, -7, &chosen) else {
        panic!("面板选中的超级表情应走文本发送");
    };
    assert_eq!(outgoing.content, "[QLottie: 13,114,3]");
    assert_eq!(outgoing.room_id, -7);
    assert!(outgoing.media.is_empty());
    // 手打的同形文本：不能被 Bridge 改写成超级表情，按普通文字元素原样发出。
    let typed = Message {
        text: "[QLottie: 13,114,3]".into(),
        ..Default::default()
    };
    let Ok(IcaCommand::SendRawMessage { room_id, content }) = command(&room, -7, &typed) else {
        panic!("手打同形文本应按普通文字发送");
    };
    assert_eq!(room_id, -7);
    assert_eq!(
        content,
        json!([{"type": "text", "data": {"text": "[QLottie: 13,114,3]"}}])
    );
    // 句中夹带的普通文本照常走文本发送：不是整串标记，Bridge 不会改写。
    let sentence = Message {
        text: "看[QLottie: 13,114,3]".into(),
        ..Default::default()
    };
    let Ok(IcaCommand::SendMessage(outgoing)) = command(&room, -7, &sentence) else {
        panic!("句中夹带仍应走文本发送");
    };
    assert_eq!(outgoing.content, "看[QLottie: 13,114,3]");

    // 带引用时两条链路都必须保留引用，且不会把引用带丢或把文字变成表情。
    let original = Message {
        id: 5,
        remote_id: "remote-5".into(),
        author: "甲".into(),
        text: "原话".into(),
        ..Default::default()
    };
    let mut quoted_room = Room {
        messages: vec![original.clone()],
        ..Default::default()
    };
    quoted_room.reply = Some(original.as_reference());
    let typed = Message {
        text: "[QLottie: 1,311]".into(),
        ..Default::default()
    };
    let Ok(IcaCommand::SendRawMessage { content, .. }) = command(&quoted_room, -7, &typed) else {
        panic!("手打同形文本按普通文字发送");
    };
    assert_eq!(
        content,
        json!([
            {"type": "reply", "data": {"id": "remote-5"}},
            {"type": "text", "data": {"text": "[QLottie: 1,311]"}}
        ])
    );
    let chosen = Message {
        text: "[QLottie: 1,311]".into(),
        super_face: true,
        ..Default::default()
    };
    let Ok(IcaCommand::SendMessage(outgoing)) = command(&quoted_room, -7, &chosen) else {
        panic!("选中的超级表情走文本发送");
    };
    assert_eq!(outgoing.content, "[QLottie: 1,311]");
    assert_eq!(
        outgoing.reply_to.expect("引用随发送保留").msg_id,
        "remote-5"
    );
}
