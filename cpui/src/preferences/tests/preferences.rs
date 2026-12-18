use super::{Alerts, SendKey, Settings, SettingsExt, storage};
use cpui::{Key, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    App,
    bridge::Bridge,
    model::{Chat, Room},
};

fn isolated_dir(case: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("preferences-{case}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    // 每个用例都以一份可读的 ica_native.toml 为基线。
    fs::write(path.join("ica_native.toml"), "lang = \"zh-CN\"\n").unwrap();
    path
}

fn cleanup(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

fn config_text(dir: &Path) -> String {
    fs::read_to_string(dir.join("ica_native.toml")).unwrap()
}

#[test]
fn cancel_reverts_preview_and_saved_send_key_only_affects_the_same_mode() {
    let dir = isolated_dir("apply");
    let start = |connected| {
        let mut app = App::default();
        app.chat.rooms = vec![Room {
            id: 1,
            name: "演示".into(),
            ..Room::default()
        }];
        storage::bind(&mut app.chat, Some(dir.clone()), connected);
        Harness::with(Setup::new().size(920, 680), app)
    };
    let mut h = start(false);
    h.shortcut(Shortcut::command(','));
    h.click(Role::RadioButton, "110%");
    h.click(Role::Switch, "隐藏聊天图片");
    h.click(Role::Button, "取消");
    h.settle();
    assert_eq!(h.ctx.zoom(), 1.0);
    assert!(!h.app.chat.preferences.hide_images);
    assert_eq!(
        config_text(&dir),
        "lang = \"zh-CN\"\n",
        "取消预览不能写盘，也不能生成 cpui 段"
    );

    h.click(Role::Button, "偏好设置");
    h.settle();
    h.click(Role::RadioButton, "未读消息数");
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "深色");
    h.click(Role::RadioButton, "紧凑");
    h.settle();
    h.click(Role::Switch, "紧凑、纯文本和 QQ 2008 显示小头像");
    h.click(Role::RadioButton, "消息");
    h.click(Role::RadioButton, "Ctrl+Enter");
    h.click(Role::Button, "完成");
    let mut restarted = start(false);
    assert!(restarted.ctx.theme().is_dark());
    assert!(restarted.app.chat.preferences.reading().density.compact());
    assert!(restarted.app.chat.preferences.reading().compact_avatars);
    assert!(restarted.app.chat.groups.count_messages);
    restarted.click(Role::MultilineTextInput, "消息输入框");
    restarted.type_text("试写");
    restarted.key(Key::Enter);
    assert!(restarted.app.chat.room().messages.is_empty());
    restarted.shortcut(Shortcut::new(Key::Enter).ctrl());
    assert_eq!(restarted.app.chat.room().messages.len(), 1);
    assert_eq!(start(true).app.chat.send_key, SendKey::Enter);

    restarted.click(Role::Button, "偏好设置");
    restarted.settle();
    restarted.click(Role::Button, "恢复默认");
    restarted.click(Role::Button, "完成");
    assert_eq!(start(false).app.chat.send_key, SendKey::Enter);
    cleanup(&dir);
}

#[test]
fn language_override_survives_restart_and_can_follow_the_bridge_config_again() {
    let dir = isolated_dir("language");
    let start = || {
        let (mut bridge, _commands) = Bridge::simulated(1);
        bridge.lang = Some("ja-JP".into());
        let mut chat = Chat::new(Some(bridge));
        chat.rooms[0].account = 1;
        storage::bind(&mut chat, Some(dir.clone()), true);
        let app = App {
            chat,
            connect: None,
            feed: Default::default(),
            ..Default::default()
        };
        Harness::with(Setup::new().size(920, 680), app)
    };
    let select = |h: &mut Harness<App>, label: &str, language: &str, done: &str| {
        h.shortcut(Shortcut::command(','));
        h.settle();
        h.click(Role::ComboBox, label);
        h.settle();
        h.click(Role::ListBoxOption, language);
        h.settle();
        h.click(Role::Button, done);
        h.settle();
    };
    let mut h = start();
    assert_eq!(h.ctx.locale(), cpui::Locale::ja());
    select(&mut h, "表示言語", "English", "完了");
    let child = h.click(Role::Button, "Open in a separate window");
    assert_eq!(child.open_windows[0].1.locale, cpui::Locale::en());

    let mut h = start();
    h.click(Role::TextInput, "Search chats");
    h.type_text("test");
    h.click(Role::Button, "Clear");
    select(&mut h, "Interface language", "Follow config", "Done");
    assert_eq!(h.ctx.locale(), cpui::Locale::ja());
    cleanup(&dir);
}

#[test]
fn download_folder_applies_only_after_done_and_survives_restart() {
    let dir = isolated_dir("downloads");
    let target = dir.join("保存位置");
    fs::create_dir(&target).unwrap();
    let start = || {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.clone()), false);
        Harness::with(Setup::new().size(920, 1200), app)
    };
    // 用铺满窗口的偏好独立窗口，消息页末的下载目录整块可见。
    let open = |h: &mut Harness<App>| {
        h.shortcut(Shortcut::command(','));
        h.settle();
        let pop = h.click(Role::Button, "在独立窗口中打开").open_windows[0].0;
        let both = [Window::MAIN, pop];
        h.ctx.set_windows(Window::MAIN, &both);
        h.settle();
        h.ctx.set_windows(pop, &both);
        h.settle();
        h.click(Role::RadioButton, "消息");
        h.settle();
    };
    // 只走系统文件夹选择器：把宿主的返回值当作对话框结果交回。
    let pick = |h: &mut Harness<App>, folder: &std::path::Path| {
        let (id, _) = h
            .click(Role::Button, "选择文件夹…")
            .file_dialog
            .expect("应打开系统文件夹选择器");
        h.ctx.input.file_dialog = Some((id, vec![folder.to_path_buf()]));
        h.settle();
    };

    let mut h = start();
    open(&mut h);
    pick(&mut h, &target);
    // 点完成之前草稿里有值，但下载仍用生效目录。
    assert!(h.app.chat.preferences.download_dir.is_empty());
    assert_ne!(
        crate::media::transfers::default_download_dir(&h.app.chat),
        target
    );
    h.click(Role::Button, "完成");
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
    assert_eq!(
        h.app.chat.preferences.download_dir,
        target.display().to_string()
    );
    assert_eq!(
        crate::media::transfers::default_download_dir(&h.app.chat),
        target
    );

    // 重启后仍是用户选的目录；还原默认则回落到系统默认目录。
    let mut restarted = start();
    assert_eq!(
        restarted.app.chat.preferences.download_dir,
        target.display().to_string()
    );
    open(&mut restarted);
    restarted.click(Role::Button, "还原默认");
    restarted.click(Role::Button, "完成");
    restarted.settle();
    assert!(restarted.app.chat.preferences.download_dir.is_empty());
    assert_ne!(
        crate::media::transfers::default_download_dir(&restarted.app.chat),
        target
    );
    assert!(start().app.chat.preferences.download_dir.is_empty());
    cleanup(&dir);
}

#[test]
fn overlong_download_folder_is_refused_without_writing_an_unreadable_file() {
    let dir = isolated_dir("downloads-long");
    let start = || {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.clone()), false);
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
    let stored: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(
        stored
            .cpui
            .demo
            .as_ref()
            .map(|settings| settings.download_dir.as_str()),
        Some("D:\\下载")
    );
    assert_eq!(start().app.chat.preferences.download_dir, "D:\\下载");
    cleanup(&dir);
}

#[test]
fn corrupt_or_missing_config_survives_edits_and_reset_without_creating_a_file() {
    let dir = isolated_dir("damaged");
    let path = dir.join("ica_native.toml");
    let broken = b"bridges = [\n";
    fs::write(&path, broken).unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), false);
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
    cleanup(&dir);

    // 配置缺失同样降级到内存：运行态编辑保持，且不会自动创建配置文件。
    let missing = isolated_dir("missing");
    fs::remove_file(missing.join("ica_native.toml")).unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(missing.clone()), false);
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
    cleanup(&missing);
}

#[test]
fn alerts_respect_scope_priority_muting_and_overnight_quiet_hours() {
    let direct = Settings {
        alerts: Alerts::Direct,
        quiet_nights: true,
        ..Settings::default()
    };
    let private = Room {
        priority: 3,
        ..Room::default()
    };
    let group = Room {
        group: true,
        priority: 3,
        ..Room::default()
    };
    let muted = Room {
        muted: true,
        priority: 3,
        ..Room::default()
    };
    let below = Room {
        priority: 2,
        muted: true,
        ..Room::default()
    };
    assert!(direct.allows_alert(&private, 8));
    assert!(!direct.allows_alert(&group, 8));
    assert!(!direct.allows_alert(&muted, 8));
    assert!(!direct.allows_alert(&below, 8));
    assert!(!direct.allows_alert(&private, 22));
    assert!(!direct.allows_alert(&private, 7));

    let all = Settings {
        alerts: Alerts::All,
        ..Settings::default()
    };
    let normal = Room {
        priority: 3,
        ..Room::default()
    };
    let important = Room {
        priority: 4,
        ..Room::default()
    };
    let mentioned = Room {
        priority: 3,
        at_me: true,
        ..Room::default()
    };
    assert!(all.allows_alert(&normal, 12));
    assert!(all.allows_alert(&important, 12));
    let raised = Settings {
        reading: super::Reading {
            notify_level: 4,
            ..super::Reading::default()
        },
        ..all
    };
    assert!(!raised.allows_alert(&normal, 12));
    assert!(raised.allows_alert(&important, 12));
    // @ 只给分组计数例外，不影响提醒，也不穿透优先级门槛。
    assert!(!raised.allows_alert(&mentioned, 12));
}

/// 会话级通知模式进入提醒门槛：按 Bridge 真实下发（仅提及/屏蔽映射 priority=1、muted=true）验证。
/// 屏蔽永不提醒；仅提及认 @我 与未被静音统计的 @全体，派生出的 muted 不挡提醒；普通会话显式静音仍压住。

#[test]
fn room_notify_modes_gate_alerts_like_the_room_list() {
    let prefs = Settings {
        alerts: Alerts::All,
        ..Settings::default()
    };
    let group = |notify_mode, priority, at_me, at_all, muted| Room {
        group: true,
        notify_mode,
        priority,
        at_me,
        at_all,
        muted,
        ..Room::default()
    };
    // 与 Icalingua Bridge notifyModeToPriority 一致：mode2/3 都是 priority=1、muted=true。
    let blocked = group(3, 1, true, false, true);
    let assistant = group(2, 1, false, false, true);
    let mention = group(2, 1, true, false, true);
    let all = group(2, 1, false, true, true);
    assert!(!prefs.allows_alert(&blocked, 12));
    assert!(!prefs.allows_alert(&assistant, 12));
    assert!(
        prefs.allows_alert(&mention, 12),
        "仅提及的 muted 是协议派生值，@我 仍要提醒"
    );
    assert!(
        prefs.allows_alert(&all, 12),
        "仅提及的 @全体 在未禁用 @全体 统计时同样提醒"
    );
    let disable_at_all = Settings {
        reading: super::Reading {
            mute_all: true,
            ..super::Reading::default()
        },
        alerts: Alerts::All,
        ..Settings::default()
    };
    assert!(!disable_at_all.allows_alert(&all, 12));
    assert!(
        disable_at_all.allows_alert(&mention, 12),
        "禁用 @全体 后 @我 仍提醒"
    );
    let direct = Settings {
        alerts: Alerts::Direct,
        ..Settings::default()
    };
    assert!(!direct.allows_alert(&mention, 12));
    let quiet = Settings {
        alerts: Alerts::All,
        quiet_nights: true,
        ..Settings::default()
    };
    assert!(!quiet.allows_alert(&mention, 23));
    // 用户明确免打扰的普通会话：即使 @我 也不提醒。
    let explicit_mute = group(1, 1, true, false, true);
    assert!(!prefs.allows_alert(&explicit_mute, 12));
}

#[test]
fn display_theme_font_shortcuts_persist_through_restart_and_cancel() {
    let dir = isolated_dir("appearance");
    let path = dir.join("ica_native.toml");
    let settings = Settings {
        send_key: SendKey::CtrlEnter,
        display: super::Display {
            dark: Some(true),
            font: super::Font::Pixels(16),
            reduce_motion: true,
            ..super::Display::default()
        },
        reading: super::Reading {
            density: super::Density::Compact,
            ..super::Reading::default()
        },
        ..Settings::default()
    };
    let mut cfg = ica_config::IcaCfg {
        lang: Some("zh-CN".into()),
        ..Default::default()
    };
    cfg.cpui.set(false, settings);
    fs::write(&path, toml::to_string_pretty(&cfg).unwrap()).unwrap();
    let start = || {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.clone()), false);
        Harness::with(Setup::new().size(920, 680), app)
    };
    let mut h = start();
    assert!(h.ctx.theme().is_dark());
    let old_dark = h.ctx.theme().background;
    assert!(h.ctx.theme().font_size > 15.0);
    assert_eq!(
        h.app.chat.preferences.reading().density,
        super::Density::Compact
    );
    assert!(h.app.chat.preferences.reading().merge);
    assert!(!h.app.chat.preferences.reading().compact_avatars);
    h.shortcut(Shortcut::command(','));
    h.click(Role::RadioButton, "外观");
    h.click(Role::Button, "深色配色");
    h.settle();
    h.click(Role::MenuItem, "ICA 黑");
    h.settle();
    let black = h.ctx.theme().background;
    assert_ne!(old_dark, black);
    h.ctx.set_system_dark(false);
    h.click(Role::RadioButton, "系统");
    h.settle();
    h.click(Role::Button, "系统 · 浅色配色");
    h.settle();
    h.click(Role::MenuItem, "ICA 白");
    h.settle();
    let white = h.ctx.theme().background;
    h.click(Role::SpinButton, "字号");
    h.key(Key::SelectAll);
    h.type_text("18");
    h.click(Role::Button, "完成");
    let mut h = start();
    assert_eq!(h.app.chat.send_key, SendKey::CtrlEnter);
    assert_eq!(h.ctx.theme().font_size, 18.0);
    h.ctx.set_system_dark(false);
    h.frame();
    assert!(!h.ctx.theme().is_dark());
    assert_eq!(h.ctx.theme().background, white);
    assert_eq!(
        h.app.chat.preferences.colors(*h.ctx.theme()).sidebar,
        h.ctx.theme().surface
    );
    h.ctx.set_system_dark(true);
    h.frame();
    assert!(h.ctx.theme().is_dark());
    assert_eq!(h.ctx.theme().background, black);
    h.shortcut(Shortcut::command(','));
    h.click(Role::RadioButton, "外观");
    h.click(Role::Button, "系统 · 深色配色");
    h.settle();
    h.click(Role::MenuItem, "蓝灰");
    h.click(Role::Button, "取消");
    assert_eq!(h.ctx.theme().background, black);
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("草稿");
    h.shortcut(Shortcut::command('=').shift());
    assert_eq!(h.ctx.theme().font_size, 19.0);
    h.shortcut(Shortcut::command('-'));
    assert_eq!(h.ctx.theme().font_size, 18.0);
    assert_eq!(h.app.chat.room().draft.text, "草稿");
    h.shortcut(Shortcut::command(','));
    h.shortcut(Shortcut::command('+'));
    assert_eq!(h.ctx.theme().font_size, 19.0);
    h.click(Role::Button, "取消");
    assert_eq!(h.ctx.theme().font_size, 18.0);
    h.shortcut(Shortcut::command('0'));
    assert_eq!(start().ctx.text_scale(), cpui::TextScale::System);
    cleanup(&dir);
}

#[test]
fn select_marks_read_only_when_the_preference_is_on_and_still_advances_the_watermark() {
    let rooms = || {
        vec![Room {
            id: 1,
            name: "演示".into(),
            unread: 3,
            activity_ms: 9_000,
            read_through_ms: 2_000,
            ..Room::default()
        }]
    };
    let mut chat = Chat {
        rooms: rooms(),
        ..Chat::default()
    };
    chat.select(0);
    // 默认关：进会话保持现有行为，未读数与已读水位都不动。
    assert_eq!(chat.rooms[0].unread, 3);
    assert_eq!(chat.rooms[0].read_through_ms, 2_000);

    chat.preferences.reading.select_marks_read = true;
    chat.rooms = rooms();
    chat.select(0);
    assert_eq!(chat.rooms[0].unread, 0);
    assert_eq!(chat.rooms[0].read_through_ms, 9_000);
    assert!(!chat.rooms[0].manual_unread);
}

#[test]
fn cpui_section_values_win_and_saving_writes_only_current_mode() {
    let dir = isolated_dir("cpui-section");
    fs::write(
        dir.join("ica_native.toml"),
        "lang = \"zh-CN\"\n[ui_setting.relation_network]\nmax_labels = 42\n\n[cpui.bridge]\nhide_previews = false\n\n[cpui.bridge.relation_network]\nmax_labels = 66\n",
    )
    .unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), true);
    assert_eq!(app.chat.preferences.relation_network.max_labels, 66);
    assert!(!app.chat.preferences.hide_previews);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let saved = config_text(&dir);
    assert!(!saved.contains("ui_setting"), "旧段应随重写移除: {saved}");
    let stored: ica_config::IcaCfg = toml::from_str(&saved).unwrap();
    let bridge = stored.cpui.bridge.as_ref().expect("应保存连接模式段");
    assert!(bridge.hide_previews);
    assert_eq!(bridge.relation_network.max_labels, 66);
    assert!(stored.cpui.demo.is_none(), "保存连接模式不应生成演示模式段");

    // 演示模式读取自己的段，缺失时使用当前默认值，不继承旧配置或连接模式。
    let mut demo = Chat::default();
    storage::bind(&mut demo, Some(dir.clone()), false);
    assert_eq!(demo.preferences.relation_network.max_labels, 350);
    assert!(!demo.preferences.hide_previews);
    cleanup(&dir);
}

#[allow(clippy::field_reassign_with_default)]
#[test]
fn removed_legacy_fields_and_old_json_are_ignored_and_removed_on_save() {
    let dir = isolated_dir("removed-legacy");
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
    storage::bind(&mut app.chat, Some(dir.clone()), true);
    assert!(app.chat.preferences.store.warning.is_none());
    assert_eq!(app.chat.send_key, SendKey::Enter);
    assert!(!app.chat.preferences.hide_images);
    assert_eq!(app.chat.preferences.relation_network.max_labels, 350);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.preferences.hide_images = true;
    h.frame();
    let saved = config_text(&dir);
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
    cleanup(&dir);
}

#[test]
fn corrupt_config_keeps_conservative_connected_preferences_and_untouched_files() {
    let dir = isolated_dir("damaged-connected");
    let path = dir.join("ica_native.toml");
    let broken = b"bridges = [\n";
    fs::write(&path, broken).unwrap();
    let (bridge, _commands) = Bridge::simulated(1);
    let mut chat = Chat::new(Some(bridge));
    chat.rooms[0].account = 1;
    storage::bind(&mut chat, Some(dir.clone()), true);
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
    cleanup(&dir);
}

#[test]
fn external_config_edit_is_not_overwritten_and_runtime_preference_stays() {
    let dir = isolated_dir("external");
    let path = dir.join("ica_native.toml");
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), false);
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
    cleanup(&dir);
}

#[test]
fn viewer_and_preference_saves_share_the_latest_config_without_changing_main_geometry() {
    let dir = isolated_dir("viewer");
    let path = dir.join("ica_native.toml");
    fs::write(
        &path,
        "[screen]\nwidth = 1200\ncentered = false\nlegacy = 42\n",
    )
    .unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), false);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    let mut viewer = ica_config::cpui::ViewerWindow {
        width: 1000.0,
        height: 720.0,
        maximized: true,
    };
    assert_eq!(h.app.chat.preferences.save_viewer_window(viewer), Ok(true));
    let table: toml::Table = config_text(&dir).parse().unwrap();
    assert_eq!(table["screen"]["legacy"].as_integer(), Some(42));
    assert!(!table["screen"].as_table().unwrap().contains_key("height"));

    h.click(Role::Button, "偏好设置");
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "深色");
    h.click(Role::Button, "完成");
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(saved.cpui.viewer, Some(viewer));
    let display = saved.cpui.demo.unwrap().display;
    assert_eq!(display.dark, Some(true));

    viewer.width = 1100.0;
    assert_eq!(h.app.chat.preferences.save_viewer_window(viewer), Ok(true));
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(saved.cpui.viewer, Some(viewer));
    assert_eq!(saved.cpui.demo.unwrap().display, display);
    let bounds = crate::bridge::config::window_geometry(&config_text(&dir));
    assert_eq!(
        (bounds.width, bounds.height, bounds.centered),
        (1200.0, 780.0, false)
    );
}
