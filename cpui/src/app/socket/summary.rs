//! 事件摘要：默认只保留事件名与参数数量，白名单字段才展示值。

use serde_json::Value;

/// 单条摘要的最大字符数；所有字段先按白名单处理，最后才截断。
const MAX_SUMMARY_CHARS: usize = 240;
/// 允许展示值的字段名；大小写不敏感。
const SAFE_KEYS: [&str; 13] = [
    "id", "count", "total", "size", "status", "ok", "kind", "type", "event", "action", "offset",
    "index", "page",
];
const MAX_SAFE_FIELDS: usize = 8;
const MAX_SAFE_STRING: usize = 32;

/// 统计参数长度；对快照优先读取 messages 数组。
pub fn payload_count(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(map) => map
            .get("messages")
            .and_then(Value::as_array)
            .map_or(map.len(), Vec::len),
        Value::Null => 0,
        _ => 1,
    }
}

/// 生成脱敏摘要：参数值默认不出现，只展示白名单字段和固定省略标记。
pub fn summarize_event(event: &str, payload: &Value) -> String {
    let mut fields = Vec::new();
    collect_safe(payload, &mut fields, 0);
    let mut text = if event.is_empty() {
        format!("{} 参数", payload_count(payload))
    } else {
        format!("{event} · {} 参数", payload_count(payload))
    };
    if !fields.is_empty() {
        text.push_str(" · ");
        text.push_str(&fields.join(", "));
    }
    text.push_str(" · …");
    truncate(text)
}

fn collect_safe(value: &Value, fields: &mut Vec<String>, depth: usize) {
    if fields.len() >= MAX_SAFE_FIELDS || depth > 4 {
        return;
    }
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if fields.len() >= MAX_SAFE_FIELDS {
                    break;
                }
                if safe_key(key) && safe_scalar(value) {
                    fields.push(format!("{key}={}", safe_scalar_text(value)));
                } else {
                    collect_safe(value, fields, depth + 1);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter().take(MAX_SAFE_FIELDS) {
                if fields.len() >= MAX_SAFE_FIELDS {
                    break;
                }
                collect_safe(item, fields, depth + 1);
            }
        }
        _ => {}
    }
}

fn safe_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SAFE_KEYS.contains(&key.as_str())
}

fn safe_scalar(value: &Value) -> bool {
    match value {
        Value::Bool(_) | Value::Number(_) => true,
        Value::String(text) => {
            !text.is_empty()
                && text.chars().count() <= MAX_SAFE_STRING
                && !text.contains("://")
                && !text.chars().any(char::is_control)
        }
        Value::Null | Value::Array(_) | Value::Object(_) => false,
    }
}

fn safe_scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn truncate(text: String) -> String {
    if text.chars().count() <= MAX_SUMMARY_CHARS {
        return text;
    }
    let mut short: String = text.chars().take(MAX_SUMMARY_CHARS).collect();
    short.push('…');
    short
}
