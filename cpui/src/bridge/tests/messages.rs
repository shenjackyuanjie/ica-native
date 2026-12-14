//! 发送副本压图：只验证长边与编码结果，不动调用方语义。

use super::{ImageQuality, send_copy};
use image::ImageFormat;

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
