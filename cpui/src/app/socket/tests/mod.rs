use serde_json::json;

use crate::app::socket::{display_origin, parse_call, summarize_event};
use crate::bridge::EventRecord;

fn record(account: usize, generation: u64) -> EventRecord {
    EventRecord {
        at: "12:00:00".into(),
        incoming: true,
        account,
        generation,
        event: "status".into(),
        summary: "status · 1 参数 · …".into(),
    }
}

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
}

#[test]
fn long_parameter_is_dropped_before_truncation_keeps_safe_fields() {
    let summary = summarize_event(
        "message",
        &json!({
            "content": "x".repeat(10_000),
            "status": "ok",
        }),
    );
    assert!(summary.contains("status=ok"), "{summary}");
    assert!(!summary.contains("xxxx"), "{summary}");
    assert!(summary.chars().count() <= 241, "{summary}");
}

#[test]
fn records_are_visible_only_to_the_same_account_and_generation() {
    let current = record(1, 3);
    let other_account = record(2, 3);
    let old_generation = record(1, 2);
    assert!(current.visible_to(1, 3));
    assert!(!other_account.visible_to(1, 3));
    assert!(!old_generation.visible_to(1, 3));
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
fn snapshot_events_keep_only_the_count() {
    let (bridge, _commands) = crate::bridge::Bridge::simulated(1);
    bridge.record_event(
        1,
        true,
        "setMessages",
        &json!({"messages": [{"content": "secret"}, {"content": "more"}]}),
    );
    let records = bridge.events_for(1, 0);
    assert_eq!(records.len(), 1);
    assert!(
        records[0].summary.contains("2 条"),
        "{}",
        records[0].summary
    );
    assert!(!records[0].summary.contains("secret"));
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

#[test]
fn parse_call_requires_an_event_and_a_json_array() {
    let (event, args) = parse_call("getGroupMembers", "[123]").unwrap();
    assert_eq!(event, "getGroupMembers");
    assert_eq!(args, vec![json!(123)]);
    assert!(parse_call("", "[]").is_err());
    assert!(parse_call("getGroupMembers", "{}").is_err());
    assert!(parse_call("getGroupMembers", "not json").is_err());
}
