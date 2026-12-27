use super::Message;
use crate::types::files::MessageFile;
use serde_json::json;

#[test]
fn message_time_accepts_bridge_millisecond_timestamps() {
    let message: Message = serde_json::from_value(json!({
        "_id": "m1",
        "senderId": 10001,
        "username": "Alice",
        "content": "hello",
        "time": 1_710_000_000_000_i64,
        "files": [],
    }))
    .unwrap();

    assert_eq!(message.time.timestamp(), 1_710_000_000);

    let recalled: Message = serde_json::from_value(json!({
        "_id": "m2",
        "senderId": 10001,
        "username": "Alice",
        "content": "",
        "time": 1_710_000_000_000_i64,
        "files": [],
        "deleted": true,
        "recallInfo": "{\"time\":1797315276660,\"operator_id\":\"吃♡(1366348913)\"}"
    }))
    .unwrap();
    let info = recalled.recall_info.expect("应解析撤回说明");
    assert_eq!(info.time, Some(1_797_315_276_660));
    assert_eq!(info.operator, "吃♡(1366348913)");
}

#[test]
fn video_file_accepts_thumbnail_aliases_without_serializing_them_back() {
    let file: MessageFile = serde_json::from_value(json!({
        "type": "video/mp4",
        "url": "https://example.invalid/video.mp4",
        "thumbUrl": "https://example.invalid/video.jpg"
    }))
    .unwrap();
    assert_eq!(
        file.thumbnail.as_deref(),
        Some("https://example.invalid/video.jpg")
    );
    let serialized = serde_json::to_value(file).unwrap();
    assert!(serialized.get("thumbUrl").is_none());
    assert!(serialized.get("thumbnail").is_none());
}
