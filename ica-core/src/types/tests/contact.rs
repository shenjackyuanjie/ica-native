use super::{FriendContact, GroupContact};
use serde_json::json;

#[test]
fn friend_contract_accepts_oicq_fallback_and_duplicate_field_names() {
    let fallback: FriendContact = serde_json::from_value(json!({
        "uin": 10001,
        "nick": "Alice",
        "remark": "同事"
    }))
    .unwrap();
    let oicq: FriendContact = serde_json::from_value(json!({
        "user_id": "10002",
        "nickname": "Bob",
        "remark": null
    }))
    .unwrap();
    let bridge: FriendContact = serde_json::from_value(json!({
        "uin": 10003,
        "user_id": "99999",
        "nick": "Carol",
        "nickname": "旧昵称",
        "remark": ""
    }))
    .unwrap();

    assert_eq!(fallback.display_name(), "同事");
    assert_eq!(oicq.uin, 10002);
    assert_eq!(oicq.display_name(), "Bob");
    assert_eq!(bridge.uin, 10003);
    assert_eq!(bridge.display_name(), "Carol");
    assert!(fallback.matches_query("ALICE"));
}

#[test]
fn group_contract_uses_negative_room_ids_and_remark_for_display() {
    let group: GroupContact = serde_json::from_value(json!({
        "group_id": "123456",
        "group_name": "开发群",
        "group_remark": "工作",
        "member_count": 200
    }))
    .unwrap();

    assert_eq!(group.room_id(), -123456);
    assert_eq!(group.display_name(), "工作");
    assert_eq!(group.room_name(), "开发群");
    assert!(group.matches_query("1234"));
    assert_eq!(group.member_count, Some(200));

    // 旧 Bridge 不下发 member_count 或值异常时仍保留群联系人，只是成员数未知。
    let legacy: GroupContact = serde_json::from_value(json!({
        "group_id": 654321,
        "group_name": "旧群"
    }))
    .unwrap();
    let malformed: GroupContact = serde_json::from_value(json!({
        "group_id": 654322,
        "group_name": "异常群",
        "member_count": "未知"
    }))
    .unwrap();
    assert_eq!(legacy.member_count, None);
    assert_eq!(malformed.member_count, None);
    assert_eq!(malformed.room_id(), -654322);
}
