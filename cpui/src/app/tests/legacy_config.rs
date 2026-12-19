use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use cpui_test::{Harness, Role, Setup};
use ica_config::cpui::{Density, StickerSort, Zoom};

use crate::app::startup::{Startup, launch};
use crate::bridge::config;

#[test]
fn legacy_startup_migrates_only_after_confirmation_keeps_backup_and_waits_to_connect() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "ica-startup-migration-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("ica_native.toml");
    let backup = dir.join("ica_native.toml.bak");
    let original = format!(
        r#"# 旧配置的注释也要备份
[[bridges]]
name = "synthetic"
url = "ws://example.invalid/socket"
private_key = "{}"

[cpui.bridge.compact]
newest_stickers = true
preload_older = false
density = "Compact"

[cpui.bridge.display]
zoom = "Small"
"#,
        "00".repeat(32)
    );
    assert!(
        config::parse(&original).is_err(),
        "此旧格式在更新前无法直接连接"
    );
    fs::write(&path, &original).unwrap();
    let app = launch(&["--config".into(), path.clone().into_os_string()]).unwrap();
    let mut h = Harness::with(Setup::new().size(380, 480), app);
    cpui::doctest::update(|control| cpui::App::update(&mut h.app, control));
    h.frame();
    h.get(Role::Label, "检测到 0.1 旧版配置");
    assert!(h.app.chat.bridge.is_none());
    assert!(!backup.exists());

    h.click(Role::Button, "迁移旧版配置");
    h.get(Role::Label, "旧文件原样备份到：");
    h.click(Role::Button, "取消");
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(!backup.exists());

    fs::write(&backup, "已有备份").unwrap();
    h.click(Role::Button, "迁移旧版配置");
    h.click(Role::Button, "备份并迁移");
    h.frame();
    h.get(
        Role::Label,
        "同名 .bak 备份已存在，原配置未修改；请先移走已有备份",
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(fs::read_to_string(&backup).unwrap(), "已有备份");
    fs::remove_file(&backup).unwrap();
    h.click(Role::Button, "备份并迁移");
    h.frame();
    assert!(
        matches!(&h.app.connect, Some(Startup::Migrated(file, saved)) if file == &path && saved == &backup)
    );
    h.get(Role::Button, "确认连接");
    assert!(h.app.chat.bridge.is_none());
    assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    let migrated = config::parse(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(migrated.bridges[0].url, "ws://example.invalid/socket");
    let preferences = migrated.cfg.cpui.bridge.unwrap();
    assert_eq!(preferences.reading.density, Density::Compact);
    assert_eq!(preferences.reading.sticker_sort, StickerSort::Newest);
    assert_eq!(preferences.display.zoom, Zoom::P90);
    let _ = fs::remove_dir_all(dir);
}
