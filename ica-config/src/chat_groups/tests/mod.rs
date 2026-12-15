use super::ChatGroup;
use serde_json::json;

#[test]
fn include_all_personal_accepts_protocol_camel_case_and_legacy_snake_case() {
    let protocol: ChatGroup = serde_json::from_value(json!({
        "name": "全部私聊",
        "index": 0,
        "rooms": [],
        "includeAllPersonal": true,
    }))
    .expect("协议聊天分组应当可以反序列化");
    assert!(protocol.include_all_personal);

    let legacy: ChatGroup = serde_json::from_value(json!({
        "name": "全部私聊",
        "rooms": [],
        "include_all_personal": true,
    }))
    .expect("旧版本地聊天分组应当可以反序列化");
    assert!(legacy.include_all_personal);
}
