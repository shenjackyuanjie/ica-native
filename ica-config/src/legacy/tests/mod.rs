use crate::{cpui::SendKey, legacy::convert};

#[test]
fn legacy_egui_preferences_preserve_accounts_and_do_not_reassign_global_noticer() {
    let source = r#"
lang = "zh-CN"
cache_path = "obsolete-cache"

[[bridges]]
name = "test-bridge"
url = "wss://example.invalid/bridge"
private_key = "unused-test-placeholder"
enable = false
allow_protocol_mismatch = true

[screen]
width = 1440
centered = false
renderer = "glow"

[custom_chat]
key_to_send_message = "CtrlEnter"
hide_chat_img = true

[ui_setting.relation_network]
max_labels = 42

[noticer]
enabled = true
auth_token = "synthetic-global-token"
default_bridge = "test-bridge"

[noticer.rooms.example]
bridge = "test-bridge"
room_id = 42
"#;
    let cfg = convert(source).unwrap().expect("识别旧版配置");
    let bridge = &cfg.bridges[0];
    assert_eq!(bridge.url, "wss://example.invalid/bridge");
    assert_eq!(bridge.private_key, "unused-test-placeholder");
    assert!(!bridge.enable && bridge.allow_protocol_mismatch);
    assert!(
        !cfg.noticer.enabled && bridge.noticer.token.is_empty() && bridge.noticer.rooms.is_empty()
    );
    let screen = cfg.screen.as_ref().unwrap();
    assert_eq!(screen.width, 1440.0);
    assert!(!screen.centered);
    let preferences = cfg.cpui.bridge.as_ref().unwrap();
    assert!(preferences.hide_images);
    assert_eq!(preferences.send_key, SendKey::CtrlEnter);
    assert_eq!(preferences.relation_network.max_labels, 42);
    let text = toml::to_string(&cfg).unwrap();
    assert!(!text.contains("synthetic-global-token"));
    assert!(!text.contains("obsolete-cache"));
    assert!(
        convert(&text).unwrap().is_none(),
        "新版配置不应再次触发迁移"
    );
}
