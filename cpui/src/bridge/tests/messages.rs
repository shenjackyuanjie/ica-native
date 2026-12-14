//! 发送副本压图：只验证长边与编码结果，不动调用方语义。

use super::{ImageQuality, command, preview_text, send_copy};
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
fn compressed_copy_caps_the_long_edge_and_shrinks_the_bytes() {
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
}

#[test]
fn transparent_png_keeps_alpha_when_it_fits_the_edge_limit() {
    let mut image = image::RgbaImage::new(600, 400);
    for (x, _, pixel) in image.enumerate_pixels_mut() {
        *pixel = image::Rgba([(x % 256) as u8, 40, 200, 128]);
    }
    let mut source = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut source), ImageFormat::Png)
        .unwrap();
    let (mime, copy) = send_copy(&source, ImageFormat::Png, ImageQuality::Standard).unwrap();
    assert_eq!(mime, "image/png");
    let decoded = image::load_from_memory(&copy).unwrap();
    assert!(decoded.color().has_alpha());
    assert_eq!((decoded.width(), decoded.height()), (600, 400));
}

#[test]
fn super_face_payload_reaches_bridge_only_when_the_panel_selected_it() {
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
}

#[test]
fn subtitle_names_super_faces_and_keeps_other_text() {
    let name = crate::chat::composer::faces::name(311).expect("311 是内置表情");
    assert_eq!(preview_text("[QLottie: 1,311]"), format!("[{name}]"));
    let long = "字".repeat(120);
    assert_eq!(preview_text(&long).chars().count(), 96);
}

#[test]
fn typed_marker_keeps_the_quote_in_the_raw_chain_while_selected_face_uses_text_send() {
    let original = Message {
        id: 5,
        remote_id: "remote-5".into(),
        author: "甲".into(),
        text: "原话".into(),
        ..Default::default()
    };
    let mut room = Room {
        messages: vec![original.clone()],
        ..Default::default()
    };
    room.reply = Some(original.as_reference());
    // 手打同形文本走 raw 链，但引用元素与文字一起保留，不丢引用也不变成表情。
    let typed = Message {
        text: "[QLottie: 1,311]".into(),
        ..Default::default()
    };
    let Ok(IcaCommand::SendRawMessage { content, .. }) = command(&room, -7, &typed) else {
        panic!("手打同形文本按普通文字发送");
    };
    assert_eq!(
        content,
        json!([
            {"type": "reply", "data": {"id": "remote-5"}},
            {"type": "text", "data": {"text": "[QLottie: 1,311]"}}
        ])
    );
    // 面板选中的超级表情仍走文本 SendMessage，真实内容与引用关系一起带给 Bridge。
    let chosen = Message {
        text: "[QLottie: 1,311]".into(),
        super_face: true,
        ..Default::default()
    };
    let Ok(IcaCommand::SendMessage(outgoing)) = command(&room, -7, &chosen) else {
        panic!("选中的超级表情走文本发送");
    };
    assert_eq!(outgoing.content, "[QLottie: 1,311]");
    assert_eq!(
        outgoing.reply_to.expect("引用随发送保留").msg_id,
        "remote-5"
    );
}
