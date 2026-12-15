use serde_json::json;

use crate::app::socket::{display_origin, summarize_event};

#[test]
fn summary_keeps_only_whitelisted_fields_and_hides_nested_secrets() {
    let summary = summarize_event(
        "socketApiResponse",
        &json!({
            "nested": {"token": "secret-token", "status": "ok"},
            "content": "private message",
            "id": 42,
        }),
    );
    assert!(summary.contains("socketApiResponse"), "{summary}");
    assert!(summary.contains("id=42"), "{summary}");
    assert!(summary.contains("status=ok"), "{summary}");
    assert!(!summary.contains("secret-token"), "{summary}");
    assert!(!summary.contains("private message"), "{summary}");
    assert!(summary.contains("…"), "{summary}");

    let long = summarize_event(
        "message",
        &json!({
            "content": "x".repeat(10_000),
            "status": "ok",
        }),
    );
    assert!(long.contains("status=ok"), "{long}");
    assert!(!long.contains("xxxx"), "{long}");
    assert!(long.chars().count() <= 241, "{long}");
}

#[test]
fn bridge_event_log_filters_account_and_generation() {
    let (bridge, _commands) = crate::bridge::Bridge::simulated(2);
    bridge.record_event(1, true, "one", &json!({"id": 1}));
    bridge.record_event(2, true, "two", &json!({"id": 2}));
    let first = bridge.events_for(1, 0);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].account, 1);
    assert!(bridge.events_for(1, 1).is_empty());
}

#[test]
fn origin_drops_userinfo_path_query_and_fragment() {
    assert_eq!(
        display_origin(Some(
            "https://user:pass@example.com:8443/path?token=secret#frag"
        )),
        "https://example.com:8443"
    );
    assert_eq!(display_origin(Some("not a url")), "已连接");
    assert_eq!(display_origin(None), "未连接");
}
