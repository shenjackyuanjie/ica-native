use super::*;

#[test]
fn removed_legacy_sections_and_fields_are_ignored_and_not_serialized() {
    let source = r#"
lang = "zh-CN"
sticker_path = "D:\\stickers"
cache_path = "D:\\cache"
image_cache_max_bytes = 123
disk_image_cache_max_bytes = 456
tokio_rt_work_thread = 7

[[bridges]]
name = "main"
url = "ws://127.0.0.1:3000"
private_key = "1111111111111111111111111111111111111111111111111111111111111111"

[screen]
width = 1280.0
height = 800.0
centered = false
vsync = false
renderer = "wgpu"
wgpu_backend = "vulkan"

[ui_setting]
clear_search_on_room_select = false
auto_fetch_history_on_room_select = true
scroll_to_bottom_after_send = false
reedit_draft_conflict_mode = "append"

[ui_setting.relation_network]
max_labels = 42

[custom_chat]
key_to_send_message = "CtrlEnter"
use_local_image_viewer = true

[agent_context]
enabled = true

[cpui.bridge]
send_key = "CtrlEnter"
"#;
    let cfg: IcaCfg = toml::from_str(source).unwrap();
    let screen = cfg.screen.as_ref().expect("[screen] 应解析");
    assert_eq!(
        (screen.width, screen.height, screen.centered),
        (1280.0, 800.0, false)
    );
    assert_eq!(
        cfg.cpui.get(true).unwrap().send_key,
        crate::cpui::SendKey::CtrlEnter
    );
    assert_eq!(cfg.cpui.get(true).unwrap().relation_network.max_labels, 350);

    let saved = toml::to_string_pretty(&cfg).unwrap();
    for removed in [
        "[screen]\nwidth = 1280.0\nheight = 800.0\ncentered = false",
        "[cpui.bridge]",
        "send_key = \"CtrlEnter\"",
    ] {
        assert!(saved.contains(removed), "当前配置应保留 {removed}: {saved}");
    }
    for removed in [
        "ui_setting",
        "custom_chat",
        "agent_context",
        "sticker_path",
        "cache_path",
        "image_cache_max_bytes",
        "disk_image_cache_max_bytes",
        "tokio_rt_work_thread",
        "vsync",
        "renderer",
        "wgpu_backend",
        "clear_search_on_room_select",
        "use_local_image_viewer",
    ] {
        assert!(
            !saved.contains(removed),
            "旧字段 {removed} 不应写回: {saved}"
        );
    }
    let reloaded: IcaCfg = toml::from_str(&saved).unwrap();
    let screen = reloaded.screen.expect("显式 [screen] 不能被省略");
    assert_eq!(
        (screen.width, screen.height, screen.centered),
        (1280.0, 800.0, false)
    );
    assert_eq!(
        reloaded.cpui.get(true).unwrap().send_key,
        crate::cpui::SendKey::CtrlEnter
    );
}

#[test]
fn screen_geometry_defaults_match_cpui_and_partial_fields_use_them() {
    let defaults = crate::Screen::default();
    assert_eq!(
        (defaults.width, defaults.height, defaults.centered),
        (1180.0, 780.0, true)
    );

    let plain: IcaCfg = toml::from_str("lang = \"zh-CN\"\n").unwrap();
    assert!(plain.screen.is_none());
    let encoded = toml::to_string_pretty(&plain).unwrap();
    assert!(!encoded.contains("[screen]"), "{encoded}");
    let reloaded: IcaCfg = toml::from_str(&encoded).unwrap();
    assert!(reloaded.screen.is_none());

    let partial: IcaCfg = toml::from_str("[screen]\nwidth = 1280.0\n").unwrap();
    let screen = partial.screen.as_ref().expect("显式 [screen] 应保留");
    assert_eq!(
        (screen.width, screen.height, screen.centered),
        (1280.0, 780.0, true)
    );
    let saved = toml::to_string_pretty(&partial).unwrap();
    let reloaded: IcaCfg = toml::from_str(&saved).unwrap();
    let screen = reloaded.screen.expect("显式 [screen] 不能被省略");
    assert_eq!(
        (screen.width, screen.height, screen.centered),
        (1280.0, 780.0, true)
    );
}

#[test]
fn command_line_config_path_has_priority() {
    let (path, source) = resolve_config_path(["--config", "custom.toml"]);
    assert_eq!(path, PathBuf::from("custom.toml"));
    assert_eq!(source, ConfigPathSource::CommandLine);
}

#[test]
fn default_config_prefers_working_directory_and_falls_back_beside_exe() {
    let working = tempfile::tempdir().unwrap();
    let installation = tempfile::tempdir().unwrap();
    let exe = installation.path().join("ica-native.exe");
    let in_cwd = working.path().join(DEFAULT_CFG_PATH);
    let beside_exe = installation.path().join(DEFAULT_CFG_PATH);
    let resolve = || search_config(Some(working.path()), Some(&exe));
    assert_eq!(resolve(), in_cwd, "没有配置时保留工作目录入口");
    std::fs::write(&beside_exe, "# 安装目录的配置").unwrap();
    assert_eq!(resolve(), beside_exe);
    std::fs::write(&in_cwd, "损坏的工作目录配置").unwrap();
    assert_eq!(resolve(), in_cwd, "损坏配置仍应报错，不能改连其它配置");
}
