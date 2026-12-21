use std::{
    fs,
    time::{Duration, Instant},
};

use cpui_test::{Harness, Role, Setup};

use super::{app_with_config, open_popped};

#[test]
fn cache_overview_opens_in_narrow_preferences_without_applying_draft() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("ica_native.toml");
    fs::write(&config, "lang = 'zh-CN'").unwrap();
    let saved = fs::read(&config).unwrap();
    let cache = temp.path().join("cache");
    let archive = cache.join("large-originals");
    fs::create_dir_all(&archive).unwrap();
    fs::write(cache.join("chat-images.sqlite3"), b"corrupt database").unwrap();
    let key = "1".repeat(64);
    fs::write(archive.join(format!("{key}.webp")), [0; 2048]).unwrap();

    let mut h = Harness::with(Setup::new().size(920, 680), app_with_config(temp.path()));
    open_popped(&mut h);
    h.resize(380, 620);
    h.settle();
    h.click(Role::RadioButton, "消息");
    h.settle();
    let entry = h.get(Role::Button, "查看聊天图片磁盘缓存");
    let cache_setting = h.get(Role::SpinButton, "聊天图片缓存天数");
    assert!(entry.rect().y < cache_setting.rect().y && cache_setting.rect().y < 620.0);
    let committed = h.app.chat.preferences.committed_reading();
    assert!(!committed.archive_large_chat_images);
    let editor = h.app.chat.preferences.editor.as_mut().unwrap();
    editor.draft.reading.chat_image_cache_days = 15;
    editor.cache_overview.test_root = Some(temp.path().to_path_buf());
    h.click(Role::Button, "查看聊天图片磁盘缓存");

    let deadline = Instant::now() + Duration::from_secs(3);
    let unavailable = "无法读取此缓存，条数和用量未知。";
    while h.find(Role::Label, unavailable).is_none() {
        assert!(
            Instant::now() < deadline,
            "后台读取尚未返回或未区分数据库损坏"
        );
        std::thread::sleep(Duration::from_millis(5));
        h.settle();
    }
    assert!(h.find(Role::Label, "此缓存为空。").is_none());
    assert!(h.find(Role::Button, "应用").is_none());
    h.click(Role::RadioButton, "大图原图");
    h.settle();
    let parts = [
        h.get(Role::Label, "总条数: 1  ·  大小: 2.0 KiB"),
        h.get(Role::Label, "文件修改（本地时间）"),
        h.get(Role::Label, "WebP"),
        h.get(Role::Label, "2.0 KiB"),
    ];
    for part in parts {
        let rect = part.rect();
        assert!(rect.x >= 0.0 && rect.x + rect.w <= 380.0 && rect.y + rect.h <= 620.0);
    }
    assert!(
        h.all(Role::Label)
            .iter()
            .all(|label| !label.name().is_some_and(|name| name.contains(&key)))
    );

    h.click(Role::Button, "返回消息设置");
    h.settle();
    assert_eq!(
        h.get(Role::SpinButton, "聊天图片缓存天数").node.value(),
        Some("15")
    );
    assert_eq!(h.app.chat.preferences.committed_reading(), committed);
    assert_eq!(fs::read(config).unwrap(), saved);
}
