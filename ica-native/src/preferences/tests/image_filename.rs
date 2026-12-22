use chrono::{FixedOffset, TimeZone};
use ica_config::cpui::ImageFilename;

use super::super::image_filename::{READABLE_FORMAT, format_timestamp, stem_at};

#[test]
fn saving_images_uses_local_time_without_allowing_unsafe_filename_suffixes() {
    let time = FixedOffset::east_opt(8 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 21, 23, 40, 34)
        .unwrap();
    let mut prefs = ImageFilename::default();
    assert_eq!(
        stem_at(&prefs, "ica-image", &time),
        "ica-image-20261221-234034"
    );
    prefs.format = READABLE_FORMAT.to_owned();
    assert_eq!(
        stem_at(&prefs, "ica-image", &time),
        "ica-image-2026-12-21_23-40-34"
    );
    prefs.format = "日%Y%%".to_owned();
    assert_eq!(stem_at(&prefs, "ica-image", &time), "ica-image-日2026%");
    prefs.timestamp = false;
    assert_eq!(stem_at(&prefs, "ica-image", &time), "ica-image");

    // 除直接路径分隔符外，strftime 也可能生成分隔符或非法字符。
    for invalid in ["../%Y", "%D", "%T", "%Y%n", "%Q", "%Y.", "%%"] {
        assert_eq!(format_timestamp(&time, invalid), None, "{invalid}");
    }
    prefs.timestamp = true;
    prefs.format = "%D".to_owned();
    assert_eq!(
        stem_at(&prefs, "ica-image", &time),
        "ica-image-20261221-234034"
    );
}
