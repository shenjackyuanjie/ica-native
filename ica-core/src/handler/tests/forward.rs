use super::{
    forward_values_summary, forward_wrapper_depth, is_forward_error_response,
    normalize_forward_values,
};
use serde_json::json;

#[test]
fn 展开数组包装并保留普通消息与统计层数() {
    // 正常的多条消息数组与单条消息对象原样返回。
    let messages = vec![json!({ "_id": "1" }), json!({ "_id": "2" })];
    assert_eq!(normalize_forward_values(messages.clone()), messages);
    let single = vec![json!({ "_id": "1" })];
    assert_eq!(normalize_forward_values(single.clone()), single);

    // 部分 bridge 会在 ACK 外多包几层单元素数组；空数组包装展开为空列表。
    let message = json!({ "_id": "284840486|914572", "content": "测试" });
    assert_eq!(
        normalize_forward_values(vec![json!([[message.clone()]])]),
        vec![message]
    );
    assert!(normalize_forward_values(vec![json!([[]])]).is_empty());

    // 日志用包装层数：嵌套两层算 2，未包装算 0。
    assert_eq!(forward_wrapper_depth(&[json!([[{ "_id": "1" }]])]), 2);
    assert_eq!(forward_wrapper_depth(&[json!({ "_id": "1" })]), 0);
}

#[test]
fn 识别主请求错误响应以决定资源回退() {
    assert!(is_forward_error_response(&[
        json!({ "_id": 0, "senderId": 0 })
    ]));
    assert!(!is_forward_error_response(&[
        json!({ "_id": 1, "senderId": 0 })
    ]));
    assert!(!is_forward_error_response(&[json!({ "_id": 0 })]));
    assert!(!is_forward_error_response(&[json!({ "senderId": 0 })]));
    assert!(!is_forward_error_response(&[
        json!({ "_id": "0", "senderId": 0 })
    ]));
    assert!(!is_forward_error_response(&[
        json!({ "_id": 0, "senderId": 0 }),
        json!({ "_id": 1, "senderId": 1 }),
    ]));
}

#[test]
fn 调试摘要不包含字段值() {
    let values = vec![json!({
        "_id": "敏感消息标识",
        "content": "敏感正文",
        "敏感扩展键": true,
        "file": { "url": "https://example.com/?rkey=敏感令牌" },
        "senderId": 123456
    })];

    let summary = forward_values_summary(&values);
    assert!(summary.contains("_id=字符串"));
    assert!(summary.contains("senderId=数字"));
    assert!(summary.contains("content"));
    assert!(!summary.contains("敏感消息标识"));
    assert!(!summary.contains("敏感正文"));
    assert!(!summary.contains("敏感扩展键"));
    assert!(!summary.contains("敏感令牌"));
    assert!(!summary.contains("123456"));
}
