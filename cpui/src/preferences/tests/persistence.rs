use std::fs;

use cpui_test::{Harness, Role, Setup};

use super::super::{SendKey, storage};
use super::{config_dir, config_text};
use crate::{App, bridge::Bridge, model::Chat};

#[test]
fn overlong_download_folder_is_refused_without_writing_an_unreadable_file() {
    let config = config_dir("downloads-long");
    let dir = config.path();
    let start = || {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
        Harness::with(Setup::new().size(920, 680), app)
    };
    let mut h = start();
    h.app.chat.preferences.download_dir = format!("D:\\{}", "长".repeat(8_000));
    h.frame();
    let path = dir.join("ica_native.toml");
    let base = fs::read(&path).unwrap();
    assert!(
        fs::read(&path).unwrap() == base,
        "超过上限的偏好不能落盘，原配置保持不变"
    );
    // 换回正常路径后保存照常工作，下次启动能读到。
    h.app.chat.preferences.download_dir = "D:\\下载".into();
    h.frame();
    let stored: ica_config::IcaCfg = toml::from_str(&config_text(dir)).unwrap();
    assert_eq!(
        stored
            .cpui
            .demo
            .as_ref()
            .map(|settings| settings.download_dir.as_str()),
        Some("D:\\下载")
    );
    assert_eq!(start().app.chat.preferences.download_dir, "D:\\下载");
}

#[test]
fn corrupt_or_missing_config_survives_edits_and_reset_without_creating_a_file() {
    let config = config_dir("damaged");
    let dir = config.path();
    let path = dir.join("ica_native.toml");
    let broken = b"bridges = [\n";
    fs::write(&path, broken).unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
    assert!(app.chat.preferences.store.warning.is_some());
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.send_key = SendKey::ShiftEnter;
    h.frame();
    assert_eq!(
        h.app.chat.send_key,
        SendKey::ShiftEnter,
        "运行态偏好不因保存失败丢失"
    );
    h.click(Role::Button, "偏好设置");
    h.click(Role::Button, "恢复默认");
    h.click(Role::Button, "完成");
    assert_eq!(fs::read(&path).unwrap(), broken);

    // 配置缺失同样降级到内存：运行态编辑保持，且不会自动创建配置文件。
    let empty = tempfile::tempdir().unwrap();
    let missing = empty.path();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(missing.to_path_buf()), false);
    assert!(app.chat.preferences.store.warning.is_some());
    assert!(!app.chat.rooms.is_empty(), "配置缺失时离线演示仍可使用");
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.frame();
    h.app.chat.preferences.hide_images = true;
    h.frame();
    assert!(h.app.chat.preferences.hide_images);
    assert!(
        !missing.join("ica_native.toml").exists(),
        "降级模式不能自动创建或覆盖配置文件"
    );
}

#[test]
fn cpui_section_values_win_and_saving_writes_only_current_mode() {
    let config = config_dir("cpui-section");
    let dir = config.path();
    fs::write(
        dir.join("ica_native.toml"),
        "lang = \"zh-CN\"\n[ui_setting.relation_network]\nmax_labels = 42\n\n[cpui.bridge]\nhide_previews = false\n\n[cpui.bridge.relation_network]\nmax_labels = 66\n",
    )
    .unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.to_path_buf()), true);
    assert_eq!(app.chat.preferences.relation_network.max_labels, 66);
    assert!(!app.chat.preferences.hide_previews);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let saved = config_text(dir);
    assert!(!saved.contains("ui_setting"), "旧段应随重写移除: {saved}");
    let stored: ica_config::IcaCfg = toml::from_str(&saved).unwrap();
    let bridge = stored.cpui.bridge.as_ref().expect("应保存连接模式段");
    assert!(bridge.hide_previews);
    assert_eq!(bridge.relation_network.max_labels, 66);
    assert!(stored.cpui.demo.is_none(), "保存连接模式不应生成演示模式段");

    // 演示模式读取自己的段，缺失时使用当前默认值，不继承旧配置或连接模式。
    let mut demo = Chat::default();
    storage::bind(&mut demo, Some(dir.to_path_buf()), false);
    assert_eq!(demo.preferences.relation_network.max_labels, 350);
    assert!(!demo.preferences.hide_previews);
}

#[allow(clippy::field_reassign_with_default)]
#[test]
fn removed_legacy_fields_and_old_json_are_ignored_and_removed_on_save() {
    let config = config_dir("removed-legacy");
    let dir = config.path();
    fs::write(
        dir.join("ica_native.toml"),
        r#"
lang = "zh-CN"
sticker_path = 'D:\stickers'
cache_path = 'D:\cache'
image_cache_max_bytes = 12345
disk_image_cache_max_bytes = 67890
tokio_rt_work_thread = 7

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
reedit_draft_conflict_mode = "skip_if_non_empty"

[ui_setting.relation_network]
max_labels = 42

[custom_chat]
key_to_send_message = "CtrlEnter"
hide_chat_img = true
use_local_image_viewer = true
"#,
    )
    .unwrap();
    // 旧 CPUI JSON 偏好不再读取、不改写。
    let old_json = r#"{"hide_images":true,"send_key":"CtrlEnter"}"#;
    fs::write(dir.join("bridge.json"), old_json).unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.to_path_buf()), true);
    assert!(app.chat.preferences.store.warning.is_none());
    assert_eq!(app.chat.send_key, SendKey::Enter);
    assert!(!app.chat.preferences.hide_images);
    assert_eq!(app.chat.preferences.relation_network.max_labels, 350);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.preferences.hide_images = true;
    h.frame();
    let saved = config_text(dir);
    for removed in [
        "custom_chat",
        "ui_setting",
        "sticker_path",
        "cache_path",
        "image_cache_max_bytes",
        "disk_image_cache_max_bytes",
        "tokio_rt_work_thread",
        "vsync",
        "renderer",
        "wgpu_backend",
    ] {
        assert!(
            !saved.contains(removed),
            "旧字段 {removed} 应在保存时移除: {saved}"
        );
    }
    assert!(saved.contains("width = 1280.0"), "{saved}");
    assert!(saved.contains("height = 800.0"), "{saved}");
    assert!(saved.contains("centered = false"), "{saved}");
    let stored: ica_config::IcaCfg = toml::from_str(&saved).unwrap();
    let screen = stored.screen.as_ref().expect("当前屏幕几何应保留");
    assert_eq!(
        (screen.width, screen.height, screen.centered),
        (1280.0, 800.0, false)
    );
    let bridge = stored.cpui.bridge.as_ref().expect("应保存当前连接模式段");
    assert!(bridge.hide_images);
    assert_eq!(bridge.send_key, SendKey::Enter);
    assert!(stored.cpui.demo.is_none());
    assert_eq!(
        fs::read_to_string(dir.join("bridge.json")).unwrap(),
        old_json
    );
}

#[test]
fn corrupt_config_keeps_conservative_connected_preferences_and_untouched_files() {
    let config = config_dir("damaged-connected");
    let dir = config.path();
    let path = dir.join("ica_native.toml");
    let broken = b"bridges = [\n";
    fs::write(&path, broken).unwrap();
    let (bridge, _commands) = Bridge::simulated(1);
    let mut chat = Chat::new(Some(bridge));
    chat.rooms[0].account = 1;
    storage::bind(&mut chat, Some(dir.to_path_buf()), true);
    assert!(chat.preferences.store.warning.is_some());
    assert!(!chat.bridge.as_ref().unwrap().avatars.enabled());
    assert!(chat.preferences.hide_avatars);
    assert!(chat.preferences.reading.manual_images);
    chat.send_key = SendKey::ShiftEnter;
    let mut h = Harness::with(
        Setup::new().size(920, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    h.frame();
    assert_eq!(h.app.chat.send_key, SendKey::ShiftEnter);
    assert_eq!(fs::read(&path).unwrap(), broken);
}

#[test]
fn external_config_edit_is_not_overwritten_and_runtime_preference_stays() {
    let config = config_dir("external");
    let dir = config.path();
    let path = dir.join("ica_native.toml");
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.frame();
    let external = format!("{}# external edit\n", fs::read_to_string(&path).unwrap());
    fs::write(&path, &external).unwrap();
    h.app.chat.preferences.hide_images = true;
    h.frame();
    let geometry = ica_config::cpui::ViewerWindow {
        width: 1000.0,
        height: 720.0,
        maximized: true,
    };
    assert!(h.app.chat.preferences.save_viewer_window(geometry).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert!(
        h.app.chat.preferences.hide_images,
        "保存失败不能回滚当前运行态偏好"
    );
}

#[test]
fn viewer_and_preference_saves_share_the_latest_config_without_changing_main_geometry() {
    let config = config_dir("viewer");
    let dir = config.path();
    let path = dir.join("ica_native.toml");
    fs::write(
        &path,
        "[screen]\nwidth = 1200\ncentered = false\nlegacy = 42\n",
    )
    .unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    let mut viewer = ica_config::cpui::ViewerWindow {
        width: 1000.0,
        height: 720.0,
        maximized: true,
    };
    assert_eq!(h.app.chat.preferences.save_viewer_window(viewer), Ok(true));
    let table: toml::Table = config_text(dir).parse().unwrap();
    assert_eq!(table["screen"]["legacy"].as_integer(), Some(42));
    assert!(!table["screen"].as_table().unwrap().contains_key("height"));

    h.click(Role::Button, "偏好设置");
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "深色");
    h.click(Role::Button, "完成");
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(dir)).unwrap();
    assert_eq!(saved.cpui.viewer, Some(viewer));
    let display = saved.cpui.demo.unwrap().display;
    assert_eq!(display.dark, Some(true));

    viewer.width = 1100.0;
    assert_eq!(h.app.chat.preferences.save_viewer_window(viewer), Ok(true));
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(dir)).unwrap();
    assert_eq!(saved.cpui.viewer, Some(viewer));
    assert_eq!(saved.cpui.demo.unwrap().display, display);
    let bounds = crate::bridge::config::window_geometry(&config_text(dir));
    assert_eq!(
        (bounds.width, bounds.height, bounds.centered),
        (1200.0, 780.0, false)
    );
}
