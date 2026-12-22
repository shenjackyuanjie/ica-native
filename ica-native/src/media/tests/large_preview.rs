use super::*;

#[test]
fn one_time_preview_shrinks_a_jpeg_larger_than_the_normal_byte_and_pixel_budgets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.jpg");
    let file = File::create(&path).unwrap();
    let (w, h) = (6000, 4000);
    let image = RgbImage::from_pixel(w, h, image::Rgb([64, 128, 192]));
    image::codecs::jpeg::JpegEncoder::new(&file)
        .encode_image(&image)
        .unwrap();
    // 底层 CDN 可以在有效 JPEG 后附加数据。用填充模拟大文件，不引入真实照片。
    file.set_len(48 << 20).unwrap();
    drop((file, image));
    let preview = decode(&path, "jpg").expect("应从大尺寸原图生成缩略预览");
    let bitmap = super::super::viewer::decode(&preview).unwrap();
    assert_eq!((bitmap.width(), bitmap.height()), (720, 480));
}
