use std::{
    fs,
    time::{Duration, Instant},
};

use cpui_test::{Harness, Role, Setup};

use super::{app_with_config, open_popped};

#[test]
fn cache_window_is_independent_and_distinguishes_an_unreadable_store() {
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
    let prefs = open_popped(&mut h);
    h.resize(380, 620);
    h.settle();
    h.click(Role::RadioButton, "存储");
    h.settle();
    let entry = h.get(Role::Button, "查看聊天图片磁盘缓存");
    let cache_setting = h.get(Role::SpinButton, "聊天图片缓存天数");
    assert!(cache_setting.rect().y < entry.rect().y && entry.rect().y < 620.0);
    let committed = h.app.chat.preferences.committed_reading();
    let editor = h.app.chat.preferences.editor.as_mut().unwrap();
    editor.draft.reading.chat_image_cache_days = 15;
    h.app.chat.preferences.cache_overview.test_root = Some(temp.path().to_path_buf());
    let window = h.click(Role::Button, "查看聊天图片磁盘缓存").open_windows[0].0;
    assert_eq!(window, crate::preferences::cache_overview::window());
    h.ctx
        .set_windows(window, &[cpui::Window::MAIN, prefs, window]);
    h.resize(900, 620);
    h.settle();
    let wait = |h: &mut Harness<crate::App>, label: &str| {
        let deadline = Instant::now() + Duration::from_secs(3);
        while h.find(Role::Label, label).is_none() {
            assert!(Instant::now() < deadline, "缓存窗口未显示 {label}");
            std::thread::sleep(Duration::from_millis(5));
            h.settle();
        }
    };
    wait(&mut h, "无法读取此缓存，条数和用量未知。");
    assert!(h.find(Role::Button, "应用").is_none());
    assert!(h.find(Role::RadioButton, "存储").is_none());
    h.click(Role::RadioButton, "大图原图");
    wait(&mut h, "WebP");
    h.ctx.set_windows(prefs, &[cpui::Window::MAIN, prefs]);
    h.settle();
    assert_eq!(
        h.get(Role::SpinButton, "聊天图片缓存天数").node.value(),
        Some("15")
    );
    assert_eq!(h.app.chat.preferences.committed_reading(), committed);
    assert_eq!(fs::read(config).unwrap(), saved);
}
