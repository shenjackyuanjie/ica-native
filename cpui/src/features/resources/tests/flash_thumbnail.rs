use super::{decode, thumbnail_url};
use crate::features::resources::browse::FlashEntry;
use image::{DynamicImage, ImageFormat};
use serde_json::json;
use std::io::Cursor;

#[test]
fn only_trusted_directory_thumbnails_are_previewed() {
    let mut row: FlashEntry = serde_json::from_value(json!({
        "name": "照片", "cli_fileid": "image", "is_dir": false, "file_type": 26,
        "physical": {"id": "original-image"},
        "url": "https://multimedia.nt.qq.com.cn/test-original",
        "thumbnail": {"urls": [
            {"url": "http://multimedia.qfile.qq.com/test-insecure"},
            {"url": "https://multimedia.qfile.qq.com.example.invalid/test-spoof"},
            {"url": "https://multimedia.qfile.qq.com/test-thumb"}
        ]}
    }))
    .unwrap();
    let selected = thumbnail_url(&row).expect("允许 QQ 闪传的实际缩略图域名");
    assert_eq!(selected.host_str(), Some("multimedia.qfile.qq.com"));
    assert_eq!(selected.path(), "/test-thumb");
    assert_eq!(
        row.wire_value().pointer("/physical/id").unwrap(),
        "original-image"
    );

    row.extra.remove("thumbnail");
    assert!(row.is_image(), "缺少缩略图时仍显示图片占位");
    assert!(thumbnail_url(&row).is_none(), "不能用原图地址回退");
}

#[test]
fn thumbnails_do_not_keep_full_size_pixels_or_decode_oversized_images() {
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::new_rgba8(width, height)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    let (width, height) = decode(&png(320, 160)).unwrap().size();
    assert!(width < 320 && height < 160);
    assert_eq!(width, height * 2);
    assert!(decode(&png(4096, 8)).is_none());
}
