use super::Message;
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
