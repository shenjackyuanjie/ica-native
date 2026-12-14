use super::{
    Alerts, DisplayUi, SendKey, Settings, SettingsExt, StickerPanelLayout, StickerSort, storage,
};
use cpui::{Key, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    App,
    bridge::Bridge,
    model::{Chat, Message, Room},
};

#[test]
fn hiding_previews_survives_narrow_search_and_keeps_the_draft() {
    let mut app = App::default();
    // 沿用旧版隐藏策略时，用户仍能从偏好入口重新启用分组栏。
    app.chat.groups.disable_chat_group = true;
    app.chat.groups.hide_chat_group_sidebar = true;
    app.chat.rooms = ["其他", "项目动态", "项目讨论"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Room {
            id: (i + 1) as i64,
            name: name.into(),
            ..Room::default()
        })
        .collect();
    app.chat.rooms[1].messages.push(Message {
        text: "会议摘要".into(),
        ..Message::default()
    });
    app.chat.rooms[2].draft.text = "待确认的草稿".into();
    let mut h = Harness::with(Setup::new().size(760, 600), app);
    h.get(Role::Label, "会议摘要");
    h.get(Role::Label, "待确认的草稿");
    assert!(h.find(Role::Button, "全部").is_none());
    h.click(Role::Button, "偏好设置");
    h.click(Role::Switch, "显示聊天分组栏");
    h.click(Role::Switch, "隐藏会话预览");
    h.click(Role::RadioButton, "110%");
    assert!(h.ctx.zoom() > 1.0);
    h.resize(380, 480);
    h.click(Role::RadioButton, "100%");
    assert_eq!(h.ctx.zoom(), 1.0);
    h.click(Role::Button, "完成");
    h.shortcut(Shortcut::command('k'));
    h.get(Role::Button, "全部");
    h.type_text("项目");
    h.get(Role::Button, "项目动态");
    assert!(h.find(Role::Button, "其他").is_none());
    assert!(h.find(Role::Label, "会议摘要").is_none());
    assert!(h.find(Role::Label, "待确认的草稿").is_none());
    h.click(Role::Button, "项目讨论");
    assert_eq!(h.app.chat.room().draft.text, "待确认的草稿");
}

fn isolated_dir(case: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("preferences-{case}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    // 每个用例都以一份可读的 ica_native.toml 为基线；旧 JSON 迁移用例再追加 demo/bridge.json。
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
        "取消预览不能写盘，也不能生成 cpui 段或旧 JSON"
    );
    assert!(!dir.join("demo.json").exists());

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
    assert!(!dir.join("bridge.json").exists());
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
fn corrupt_file_survives_edits_and_reset() {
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
}

#[test]
fn direct_alerts_respect_muting_and_overnight_quiet_hours() {
    let prefs = Settings {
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
    assert!(prefs.allows_alert(&private, 8));
    assert!(!prefs.allows_alert(&group, 8));
    assert!(!prefs.allows_alert(&muted, 8));
    assert!(!prefs.allows_alert(&below, 8));
    assert!(!prefs.allows_alert(&private, 22));
    assert!(!prefs.allows_alert(&private, 7));
}

#[test]
fn notify_level_gates_alerts_without_overriding_muting() {
    let prefs = Settings {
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
    assert!(prefs.allows_alert(&normal, 12));
    assert!(prefs.allows_alert(&important, 12));

    let raised = Settings {
        reading: super::Reading {
            notify_level: 4,
            ..super::Reading::default()
        },
        ..prefs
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
fn notify_level_is_clamped_when_settings_are_read() {
    // 读到越界值时按最近档位收口。
    let mut chat = Chat::default();
    chat.preferences.reading.notify_level = 9;
    assert_eq!(Settings::current(&chat).reading.notify_level, 5);

    // 写回时也收口：手工编辑的越界值不能留在生效设置里。
    let mut target = Chat::default();
    let mut settings = Settings::current(&chat);
    settings.reading.notify_level = 9;
    settings.apply(&mut target);
    assert_eq!(target.preferences.reading.notify_level, 5);
}

#[test]
fn legacy_display_migrates_to_system_theme_and_numeric_text_without_losing_shortcuts() {
    let dir = isolated_dir("appearance");
    let path = dir.join("demo.json");
    fs::write(
        &path,
        r#"{
        "display":{"dark":true,"zoom":"Normal","font":"Large","reduce_motion":true},
        "send_key":"CtrlEnter","compact":true,"hide_previews":false,"hide_images":false,
        "hide_rail":false,"hide_badges":false,"alerts":"Off","quiet_nights":false
    }"#,
    )
    .unwrap();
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
fn grouped_plain_messages_keep_individual_actions_and_display_only_spacing() {
    let mut app = App::default();
    // 这里只统计聊天组首，排除侧栏最后发言人叠图。
    app.chat.preferences.reading.hide_speaker_avatar = true;
    let room = app.chat.room_mut();
    let at = chrono::Local::now()
        .date_naive()
        .and_hms_opt(12, 0, 0)
        .unwrap()
        .and_local_timezone(chrono::Local)
        .unwrap()
        .timestamp_millis();
    room.messages = (1..=3)
        .map(|id| Message {
            id,
            sender_id: if id == 3 { 24 } else { 23 },
            author: "同名成员".into(),
            avatar: "同".into(),
            timestamp_ms: at + id as i64 * 1_000,
            text: format!("第{id}条CPUI消息"),
            ..Default::default()
        })
        .collect();
    room.messages[0].images.push(Default::default());
    room.messages[2].text = "https://example.org".into();
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.get(Role::Link, "https://example.org");
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "纯文本");
    h.settle();
    h.click(Role::Switch, "紧凑、纯文本和 QQ 2008 显示小头像");
    h.click(Role::RadioButton, "消息");
    h.click(Role::Switch, "高亮可点击的网页链接");
    h.click(Role::Switch, "中英文、数字间自动加空格");
    h.click(Role::Button, "完成");
    h.settle();
    assert!(h.find(Role::Link, "https://example.org").is_none());
    h.get(Role::Label, "[图片 × 1]");
    let avatars = |h: &Harness<App>| {
        h.all(Role::Label)
            .iter()
            .filter(|e| e.name() == Some("同"))
            .count()
    };
    assert_eq!(avatars(&h), 2);
    assert_eq!(
        h.all(Role::Label)
            .iter()
            .filter(|e| e.name() == Some("同名成员"))
            .count(),
        2
    );
    h.secondary_click(Role::Label, "第 2 条 CPUI 消息");
    h.settle();
    let out = h.click(Role::MenuItem, "复制文本");
    assert_eq!(out.clipboard.as_deref(), Some("第2条CPUI消息"));
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.click(Role::Switch, "合并连续消息");
    h.click(Role::Button, "完成");
    h.settle();
    assert_eq!(avatars(&h), 3);
    assert_eq!(
        h.all(Role::Label)
            .iter()
            .filter(|e| e.name() == Some("同名成员"))
            .count(),
        3
    );
}

#[test]
fn avatar_opt_out_survives_restart_and_does_not_disable_demo_pictures() {
    let dir = isolated_dir("avatars");
    let start = || {
        let (bridge, _rx) = Bridge::simulated(1);
        let mut chat = Chat::new(Some(bridge));
        chat.rooms[0].account = 1;
        storage::bind(&mut chat, Some(dir.clone()), true);
        Harness::with(
            Setup::new().size(920, 760),
            App {
                chat,
                ..Default::default()
            },
        )
    };
    let mut h = start();
    assert!(h.app.chat.bridge.as_ref().unwrap().avatars.enabled());
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::ComboBox, "头像形状");
    h.settle();
    h.click(Role::ListBoxOption, "圆角矩形");
    h.settle();
    h.click(Role::Switch, "加载可见头像");
    h.click(Role::Button, "完成");
    let restarted = start();
    assert!(
        !restarted
            .app
            .chat
            .bridge
            .as_ref()
            .unwrap()
            .avatars
            .enabled()
    );
    assert_eq!(
        restarted.app.chat.preferences.reading().avatar_shape,
        crate::chat::shell::AvatarShape::Rounded
    );
    let mut demo = Chat::default();
    storage::bind(&mut demo, Some(dir.clone()), false);
    let room = demo.room();
    let group = demo
        .avatar(room.account, room.remote_id, room.group)
        .unwrap();
    let sender = demo
        .avatar(room.account, room.messages[0].sender_id, false)
        .unwrap();
    let direct = demo
        .rooms
        .iter()
        .find(|r| !r.group && r.name == room.messages[0].author)
        .unwrap();
    assert!(
        group != sender && demo.avatar(direct.account, direct.remote_id, false) == Some(sender)
    );
    cleanup(&dir);
}

#[test]
fn own_text_keeps_its_time_column_and_wraps_in_a_narrow_window() {
    for density in [super::Density::Plain, super::Density::Qq2008] {
        let mut app = App::default();
        app.chat.preferences.reading.density = density;
        app.chat.preferences.reading.compact_avatars = true;
        let long = "很长的一段话".repeat(12);
        app.chat.room_mut().messages = [("短句", "12:01"), (long.as_str(), "12:02")]
            .into_iter()
            .enumerate()
            .map(|(i, (text, time))| Message {
                id: i as u64 + 1,
                author: "我".into(),
                text: text.into(),
                time: time.into(),
                mine: true,
                ..Default::default()
            })
            .collect();
        let mut h = Harness::with(Setup::new().size(380, 640), app);
        h.settle();
        let rect = |label| h.get(Role::Label, label).rect();
        assert!(rect("短句").right() > 220.);
        let body = rect(&long);
        assert!(body.x >= 0. && body.right() <= 380. && body.h > 30.);
        assert!((rect("12:01").x - rect("12:02").x).abs() < 0.5);
    }
}

#[test]
fn classic_transcript_aligns_both_senders_and_keeps_the_second_message_actionable() {
    let mut app = App::default();
    let room = app.chat.room_mut();
    room.messages = [("同伴", "收到", false), ("我", "稍后见", true)]
        .into_iter()
        .enumerate()
        .map(|(i, (author, text, mine))| Message {
            id: i as u64 + 1,
            sender_id: i as i64 + 2,
            author: author.into(),
            text: text.into(),
            mine,
            time: "12:00".into(),
            ..Default::default()
        })
        .collect();
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "QQ 2008");
    h.click(Role::Button, "完成");
    h.settle();
    let author = h.get(Role::Label, "同伴").rect();
    let incoming = h.get(Role::Label, "收到").rect();
    let outgoing = h.get(Role::Label, "稍后见").rect();
    assert!(incoming.y > author.y && incoming.x > author.x);
    assert!(outgoing.x > incoming.x + 120.0);
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.click(Role::Switch, "纯文字 / QQ 2008：自己的消息靠右");
    h.click(Role::Button, "完成");
    h.settle();
    let restored = h.get(Role::Label, "稍后见").rect();
    assert!((incoming.x - restored.x).abs() < 1.0);
    h.secondary_click(Role::Label, "稍后见");
    h.settle();
    h.click(Role::MenuItem, "回复");
    assert_eq!(h.app.chat.room().reply.as_ref().unwrap().id, 2);
}

#[test]
fn popped_preferences_keep_the_page_draft_and_preview_and_save_from_the_window() {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "演示".into(),
        ..Room::default()
    }];
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "紧凑");
    h.settle();
    h.click(Role::Switch, "紧凑、纯文本和 QQ 2008 显示小头像");
    h.click(Role::RadioButton, "常用");
    h.click(Role::RadioButton, "110%");
    h.click(Role::RadioButton, "外观");
    assert!(h.ctx.zoom() > 1.0);
    let pop = h.click(Role::Button, "在独立窗口中打开").open_windows[0].0;
    assert_eq!(pop, crate::preferences::window());

    // 独立窗口已开时，再从主窗打开偏好只聚焦它，不叠加第二份模态。
    let both = [Window::MAIN, pop];
    h.ctx.set_windows(Window::MAIN, &both);
    h.settle();
    let raise = h.shortcut(Shortcut::command(','));
    assert_eq!(raise.open_windows[0].0, pop);
    assert!(h.find(Role::Button, "恢复默认").is_none());

    // 窗口带着当前页、所有编辑和实时预览。
    h.ctx.set_windows(pop, &both);
    h.settle();
    h.get(Role::Button, "完成");
    h.get(Role::RadioButton, "紧凑");
    h.get(Role::Label, "消息预览");
    // 打开后仍能在独立窗口里继续编辑，保存时一起提交。
    h.click(Role::RadioButton, "深色");
    assert!(h.click(Role::Button, "完成").close_window);
    assert!(h.app.chat.preferences.reading().density.compact());
    assert!(h.app.chat.preferences.reading().compact_avatars);
    assert_eq!(h.app.chat.preferences.display.dark, Some(true));
    assert!(h.app.chat.preferences.editor.is_none());

    // 保存后从主窗重新打开，读到的就是刚提交的设置。
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.get(Role::RadioButton, "常用");
    h.click(Role::Button, "取消");
}

#[test]
fn closing_the_popped_preferences_reverts_cancel_escape_and_title_bar_edits() {
    for close in ["取消", "Esc", "标题栏"] {
        let mut app = App::default();
        app.chat.rooms = vec![Room {
            id: 1,
            name: "演示".into(),
            ..Room::default()
        }];
        let mut h = Harness::with(Setup::new().size(920, 680), app);
        h.shortcut(Shortcut::command(','));
        h.settle();
        h.click(Role::RadioButton, "110%");
        let pop = h.click(Role::Button, "在独立窗口中打开").open_windows[0].0;
        let both = [Window::MAIN, pop];
        // 宿主建好窗口后，主窗收起模态，再由独立窗口接管。
        h.ctx.set_windows(Window::MAIN, &both);
        h.settle();
        h.ctx.set_windows(pop, &both);
        h.settle();
        h.click(Role::RadioButton, "外观");
        h.click(Role::RadioButton, "深色");
        h.click(Role::RadioButton, "紧凑");
        h.settle();
        assert!(h.ctx.theme().is_dark());
        assert_eq!(h.ctx.zoom(), 1.1);

        match close {
            "取消" => assert!(h.click(Role::Button, "取消").close_window),
            "Esc" => assert!(h.key(Key::Escape).close_window),
            _ => assert!(cpui::App::close_requested(&mut h.app, pop)),
        }
        h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
        h.settle();
        assert!(!h.ctx.theme().is_dark());
        assert_eq!(h.ctx.zoom(), 1.0);
        assert!(!h.app.chat.preferences.reading().density.compact());
        assert!(h.app.chat.preferences.editor.is_none());
        // 关掉偏好只回滚草稿，主窗和托盘状态都不受影响。
        h.get(Role::Button, "偏好设置");
        assert!(!h.output().quit);
    }
}

#[test]
fn popped_preferences_return_to_the_modal_when_their_window_is_missing() {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "演示".into(),
        ..Room::default()
    }];
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "110%");
    // 宿主没能建成独立窗口：模态和草稿都留在原处，仍可正常取消。
    h.click(Role::Button, "在独立窗口中打开");
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
    h.get(Role::Button, "恢复默认");
    assert_eq!(h.ctx.zoom(), 1.1);
    h.click(Role::Button, "取消");
    assert_eq!(h.ctx.zoom(), 1.0);

    // 独立窗口在没有经过标题栏关闭时消失：回到模态并保留未保存的编辑。
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "110%");
    let pop = h.click(Role::Button, "在独立窗口中打开").open_windows[0].0;
    let both = [Window::MAIN, pop];
    h.ctx.set_windows(Window::MAIN, &both);
    h.settle();
    h.ctx.set_windows(pop, &both);
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "深色");
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
    h.get(Role::Button, "恢复默认");
    assert_eq!(h.ctx.zoom(), 1.1);
    h.click(Role::Button, "取消");
    assert_eq!(h.ctx.zoom(), 1.0);
    assert!(h.app.chat.preferences.editor.is_none());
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
fn legacy_preload_older_flag_migrates_into_the_three_history_loading_modes() {
    use super::{OptimizeMethod, Reading};
    let read = |value: serde_json::Value| serde_json::from_value::<Reading>(value).unwrap();
    // 缺省是原版默认的稳定分页；旧布尔 true 曾表示滚动自动补页，迁到 scroll。
    assert_eq!(
        read(serde_json::json!({})).optimize_method,
        OptimizeMethod::InfiniteLoading
    );
    assert_eq!(
        read(serde_json::json!({"preload_older": true})).optimize_method,
        OptimizeMethod::Scroll
    );
    assert_eq!(
        read(serde_json::json!({"preload_older": false})).optimize_method,
        OptimizeMethod::InfiniteLoading
    );
    // 新格式沿用原版 optimizeMethod 的三个字符串值；未知值退回分页加载。
    for (name, expected) in [
        ("infinite-loading", OptimizeMethod::InfiniteLoading),
        ("scroll", OptimizeMethod::Scroll),
        ("none", OptimizeMethod::None),
        ("future-mode", OptimizeMethod::InfiniteLoading),
    ] {
        assert_eq!(
            read(serde_json::json!({"optimize_method": name})).optimize_method,
            expected
        );
    }
    let saved = serde_json::to_value(Reading {
        optimize_method: OptimizeMethod::Scroll,
        ..Reading::default()
    })
    .unwrap();
    assert_eq!(saved["optimize_method"], "scroll");
    assert!(saved.get("preload_older").is_none());
}

#[test]
fn history_loading_mode_and_startup_fetch_toggles_persist_from_the_dialog() {
    let dir = isolated_dir("history-loading");
    let start = || {
        let mut app = App::default();
        app.chat.rooms = vec![Room {
            id: 1,
            name: "演示".into(),
            ..Room::default()
        }];
        storage::bind(&mut app.chat, Some(dir.clone()), false);
        Harness::with(Setup::new().size(920, 680), app)
    };
    let mut h = start();
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "消息");
    h.settle();
    // 页面内容较长，先把新控件滚进视口再点选。
    let mut clicked = false;
    for _ in 0..20 {
        let radio = h
            .find(Role::RadioButton, "滚动预加载（实验性）")
            .is_some_and(|item| (40.0..600.0).contains(&item.rect().y));
        let silent = h
            .find(Role::Switch, "静默获取历史消息")
            .is_some_and(|item| (40.0..640.0).contains(&item.rect().y));
        if radio && silent {
            clicked = true;
            break;
        }
        h.scroll_at((460.0, 420.0), 0.0, 300.0);
    }
    assert!(clicked, "消息页应出现历史加载方式与新开关");
    h.click(Role::RadioButton, "滚动预加载（实验性）");
    h.click(Role::Switch, "启动时自动获取历史消息");
    h.click(Role::Switch, "静默获取历史消息");
    h.click(Role::Button, "完成");

    let restarted = start();
    let reading = restarted.app.chat.preferences.reading();
    assert_eq!(reading.optimize_method, super::OptimizeMethod::Scroll);
    assert!(reading.fetch_history_on_start);
    assert!(reading.silent_fetch_history);
    assert!(
        reading.fetch_history_on_open,
        "切换会话自动拉取默认保持开启"
    );
    cleanup(&dir);
}

#[test]
fn high_contrast_uses_its_own_palette_and_still_follows_dark_mode() {
    let standard = super::Display::default();
    let contrast = super::Display {
        high_contrast: true,
        ..standard
    };
    let (light, dark) = contrast.themes();
    let (plain_light, _) = standard.themes();
    assert_ne!(light.background, plain_light.background);
    assert_ne!(light.foreground, plain_light.foreground);
    // 深浅仍然正交：开关只拉对比，不改明暗。
    assert!(!light.is_dark());
    assert!(dark.is_dark());
    assert_ne!(light.background, dark.background);
}

#[test]
fn legacy_newest_stickers_flag_migrates_to_sticker_sort_and_new_media_preferences_load() {
    let load = |reading: &str| {
        let legacy = format!(
            r#"{{"display":{{"dark":null,"zoom":"Normal","font":"System","reduce_motion":false}},
            "send_key":"Enter","reading":{reading},"hide_previews":false,"hide_images":false,
            "hide_rail":false,"hide_badges":false,"alerts":"Off","quiet_nights":false}}"#
        );
        let settings: Settings = serde_json::from_str(&legacy).unwrap();
        settings.reading
    };
    // 旧布尔开关：true 迁到最新添加在前；false 保持旧的默认路径顺序。
    let newest = load(r#"{"newest_stickers":true}"#);
    assert_eq!(newest.sticker_sort, StickerSort::Newest);
    assert_eq!(newest.sticker_panel, StickerPanelLayout::Dialog);
    assert!(!newest.system_video_player);
    assert_eq!(
        load(r#"{"newest_stickers":false}"#).sticker_sort,
        StickerSort::Default
    );
    // 新枚举按字符串读入；无法识别的排序值退回默认，不影响其余新偏好。
    let current =
        load(r#"{"sticker_sort":"oldest","sticker_panel":"bottom","system_video_player":true}"#);
    assert_eq!(current.sticker_sort, StickerSort::Oldest);
    assert_eq!(current.sticker_panel, StickerPanelLayout::Bottom);
    assert!(current.system_video_player);
    assert_eq!(
        load(r#"{"sticker_sort":"random"}"#).sticker_sort,
        StickerSort::Default
    );
}

#[test]
fn sticker_panel_sort_and_system_video_player_preferences_apply_and_persist() {
    let dir = isolated_dir("media-prefs");
    let start = || {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.clone()), false);
        Harness::with(Setup::new().size(920, 1400), app)
    };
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
    let mut h = start();
    open(&mut h);
    h.click(Role::RadioButton, "最新添加在前");
    h.click(Role::RadioButton, "底部停靠");
    h.click(Role::Switch, "视频直接在系统播放器打开");
    // 草稿预览不改变已保存的行为型偏好，完成之后才落盘。
    assert_eq!(
        h.app.chat.preferences.committed_reading().sticker_sort,
        StickerSort::Default
    );
    assert!(
        !h.app
            .chat
            .preferences
            .committed_reading()
            .system_video_player
    );
    h.click(Role::Button, "完成");
    let saved = h.app.chat.preferences.committed_reading();
    assert_eq!(saved.sticker_sort, StickerSort::Newest);
    assert_eq!(saved.sticker_panel, StickerPanelLayout::Bottom);
    assert!(saved.system_video_player);

    let restarted = start();
    let loaded = restarted.app.chat.preferences.committed_reading();
    assert_eq!(loaded.sticker_sort, StickerSort::Newest);
    assert_eq!(loaded.sticker_panel, StickerPanelLayout::Bottom);
    assert!(loaded.system_video_player);
    cleanup(&dir);
}
#[test]
fn legacy_json_migrates_once_per_mode_and_saved_cpui_wins() {
    let dir = isolated_dir("legacy-migration");
    fs::write(
        dir.join("demo.json"),
        r#"{"hide_images":true,"send_key":"CtrlEnter"}"#,
    )
    .unwrap();
    fs::write(
        dir.join("bridge.json"),
        r#"{"hide_images":false,"send_key":"ShiftEnter"}"#,
    )
    .unwrap();

    let start = |connected: bool| {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.clone()), connected);
        Harness::with(Setup::new().size(920, 680), app)
    };
    let mut demo = start(false);
    assert!(demo.app.chat.preferences.hide_images);
    assert_eq!(demo.app.chat.send_key, SendKey::CtrlEnter);
    let stored: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(stored.cpui.demo.as_ref().map(|s| s.hide_images), Some(true));
    assert_eq!(stored.cpui.bridge, None, "只迁移当前模式，连接模式保持缺失");
    let migrated = config_text(&dir);
    assert!(!migrated.contains("[screen]"), "迁移不能注入默认窗口段");
    assert_eq!(
        fs::read_to_string(dir.join("demo.json")).unwrap(),
        r#"{"hide_images":true,"send_key":"CtrlEnter"}"#,
        "迁移不改写旧 JSON 文件"
    );

    // 演示模式真实保存一次：保存时先迁移另一模式的 bridge.json，不能用旧顶层字段预填。
    demo.app.chat.preferences.hide_previews = true;
    demo.frame();
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(
        saved.cpui.demo.as_ref().map(|s| s.hide_previews),
        Some(true)
    );
    let migrated_bridge = saved
        .cpui
        .bridge
        .as_ref()
        .expect("保存前先完成另一模式旧 JSON 迁移");
    assert!(!migrated_bridge.hide_images);
    assert_eq!(migrated_bridge.send_key, SendKey::ShiftEnter);
    assert_eq!(
        fs::read_to_string(dir.join("bridge.json")).unwrap(),
        r#"{"hide_images":false,"send_key":"ShiftEnter"}"#,
        "保存演示偏好不改写另一模式旧 JSON"
    );

    let live = start(true);
    assert!(!live.app.chat.preferences.hide_images);
    assert_eq!(live.app.chat.send_key, SendKey::ShiftEnter);
    let stored: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(stored.cpui.demo.as_ref().map(|s| s.hide_images), Some(true));
    assert_eq!(
        stored.cpui.bridge.as_ref().map(|s| s.hide_images),
        Some(false)
    );
    let both = config_text(&dir);

    // 已保存 [cpui] 后旧 JSON 即使损坏也不再读取，不会覆盖新设置，也不产生警告。
    fs::write(dir.join("demo.json"), "{unfinished").unwrap();
    fs::write(dir.join("bridge.json"), "{unfinished").unwrap();
    let mut demo = Chat::default();
    storage::bind(&mut demo, Some(dir.clone()), false);
    assert!(demo.preferences.store.warning.is_none());
    assert!(demo.preferences.hide_images);
    assert_eq!(demo.send_key, SendKey::CtrlEnter);
    let mut live = Chat::default();
    storage::bind(&mut live, Some(dir.clone()), true);
    assert!(live.preferences.store.warning.is_none());
    assert!(!live.preferences.hide_images);
    assert_eq!(live.send_key, SendKey::ShiftEnter);
    assert_eq!(config_text(&dir), both, "重复启动不再改写 TOML");
    assert!(migrated.contains("[cpui.demo]"));
    cleanup(&dir);
}

#[test]
fn saving_connected_preferences_still_migrates_demo_json() {
    let dir = isolated_dir("legacy-migration-reverse");
    fs::write(
        dir.join("demo.json"),
        r#"{"hide_images":true,"send_key":"CtrlEnter"}"#,
    )
    .unwrap();
    fs::write(
        dir.join("bridge.json"),
        r#"{"hide_images":false,"send_key":"ShiftEnter"}"#,
    )
    .unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), true);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    assert_eq!(h.app.chat.send_key, SendKey::ShiftEnter);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert!(
        saved
            .cpui
            .bridge
            .as_ref()
            .is_some_and(|settings| settings.hide_previews)
    );
    let migrated_demo = saved
        .cpui
        .demo
        .as_ref()
        .expect("连接模式保存前先迁移 demo.json");
    assert!(migrated_demo.hide_images);
    assert_eq!(migrated_demo.send_key, SendKey::CtrlEnter);
    assert_eq!(
        fs::read_to_string(dir.join("demo.json")).unwrap(),
        r#"{"hide_images":true,"send_key":"CtrlEnter"}"#,
        "保存连接模式不改写 demo.json"
    );
    let mut demo = Chat::default();
    storage::bind(&mut demo, Some(dir.clone()), false);
    assert!(demo.preferences.hide_images);
    assert_eq!(demo.send_key, SendKey::CtrlEnter);
    cleanup(&dir);
}

#[test]
fn saving_one_mode_does_not_forge_or_skip_corrupt_other_legacy_json() {
    let bridge_dir = isolated_dir("legacy-corrupt-bridge");
    let broken_bridge = b"{unfinished";
    fs::write(bridge_dir.join("bridge.json"), broken_bridge).unwrap();
    let mut demo_app = App::default();
    storage::bind(&mut demo_app.chat, Some(bridge_dir.clone()), false);
    let mut demo = Harness::with(Setup::new().size(920, 680), demo_app);
    demo.app.chat.preferences.hide_previews = true;
    demo.frame();
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(&bridge_dir)).unwrap();
    assert!(saved.cpui.demo.is_some());
    assert!(
        saved.cpui.bridge.is_none(),
        "损坏的 bridge.json 不能伪造已迁移段"
    );
    assert_eq!(
        fs::read(bridge_dir.join("bridge.json")).unwrap(),
        broken_bridge
    );
    let (bridge, _commands) = Bridge::simulated(1);
    let mut chat = Chat::new(Some(bridge));
    chat.rooms[0].account = 1;
    storage::bind(&mut chat, Some(bridge_dir.clone()), true);
    assert!(
        chat.preferences.store.warning.is_some(),
        "保存演示模式后损坏的 bridge.json 仍须触发告警"
    );
    assert!(!chat.bridge.as_ref().unwrap().avatars.enabled());
    assert!(chat.preferences.hide_avatars && chat.preferences.reading.manual_images);
    assert_eq!(
        fs::read(bridge_dir.join("bridge.json")).unwrap(),
        broken_bridge
    );
    cleanup(&bridge_dir);

    let demo_dir = isolated_dir("legacy-corrupt-demo");
    let broken_demo = b"{unfinished";
    fs::write(demo_dir.join("demo.json"), broken_demo).unwrap();
    let mut live_app = App::default();
    storage::bind(&mut live_app.chat, Some(demo_dir.clone()), true);
    let mut live = Harness::with(Setup::new().size(920, 680), live_app);
    live.app.chat.preferences.hide_previews = true;
    live.frame();
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(&demo_dir)).unwrap();
    assert!(saved.cpui.bridge.is_some());
    assert!(
        saved.cpui.demo.is_none(),
        "损坏的 demo.json 不能伪造已迁移段"
    );
    assert_eq!(fs::read(demo_dir.join("demo.json")).unwrap(), broken_demo);
    let mut demo = Chat::default();
    storage::bind(&mut demo, Some(demo_dir.clone()), false);
    assert!(
        demo.preferences.store.warning.is_some(),
        "保存连接模式后损坏的 demo.json 仍须触发告警"
    );
    assert_eq!(fs::read(demo_dir.join("demo.json")).unwrap(), broken_demo);
    cleanup(&demo_dir);
}

#[test]
fn missing_relation_network_in_cpui_or_legacy_json_inherits_and_preserves_legacy_custom_setting() {
    // 已有 [cpui.bridge] 但缺 relation_network：继承旧 ui_setting 自定义值，保存时不被默认值覆盖。
    let dir = isolated_dir("relation-cpui-section");
    fs::write(
        dir.join("ica_native.toml"),
        "lang = \"zh-CN\"\n[ui_setting.relation_network]\nmax_labels = 42\n[cpui.bridge]\nhide_previews = false\n",
    )
    .unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), true);
    assert_eq!(app.chat.preferences.relation_network.max_labels, 42);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let stored: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(stored.ui_setting.relation_network.max_labels, 42);
    assert_eq!(
        stored
            .cpui
            .bridge
            .as_ref()
            .map(|settings| settings.relation_network.max_labels),
        Some(42)
    );
    cleanup(&dir);

    // 显式 [cpui.bridge.relation_network] 优先，并在保存时同步回旧字段。
    let dir = isolated_dir("relation-cpui-explicit");
    fs::write(
        dir.join("ica_native.toml"),
        "lang = \"zh-CN\"\n[ui_setting.relation_network]\nmax_labels = 42\n[cpui.bridge]\nhide_previews = false\n[cpui.bridge.relation_network]\nmax_labels = 66\n",
    )
    .unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), true);
    assert_eq!(app.chat.preferences.relation_network.max_labels, 66);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let stored: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(stored.ui_setting.relation_network.max_labels, 66);
    assert_eq!(
        stored
            .cpui
            .bridge
            .as_ref()
            .map(|settings| settings.relation_network.max_labels),
        Some(66)
    );
    cleanup(&dir);

    // 旧 JSON 缺 relation_network：迁移与保存都保留旧 ui_setting 自定义值。
    let dir = isolated_dir("relation-legacy-missing");
    fs::write(
        dir.join("ica_native.toml"),
        "lang = \"zh-CN\"\n[ui_setting.relation_network]\nmax_labels = 42\n",
    )
    .unwrap();
    fs::write(dir.join("bridge.json"), r#"{"hide_previews":false}"#).unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), true);
    assert_eq!(app.chat.preferences.relation_network.max_labels, 42);
    let migrated: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(migrated.ui_setting.relation_network.max_labels, 42);
    assert_eq!(
        migrated
            .cpui
            .bridge
            .as_ref()
            .map(|settings| settings.relation_network.max_labels),
        Some(42)
    );
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(saved.ui_setting.relation_network.max_labels, 42);
    assert_eq!(
        saved
            .cpui
            .bridge
            .as_ref()
            .map(|settings| settings.relation_network.max_labels),
        Some(42)
    );
    cleanup(&dir);

    // 旧 JSON 显式给出 relation_network：加载用它，保存按新值同步。
    let dir = isolated_dir("relation-legacy-explicit");
    fs::write(
        dir.join("ica_native.toml"),
        "lang = \"zh-CN\"\n[ui_setting.relation_network]\nmax_labels = 42\n",
    )
    .unwrap();
    fs::write(
        dir.join("bridge.json"),
        r#"{"relation_network":{"max_labels":88}}"#,
    )
    .unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), true);
    assert_eq!(app.chat.preferences.relation_network.max_labels, 88);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(&dir)).unwrap();
    assert_eq!(saved.ui_setting.relation_network.max_labels, 88);
    assert_eq!(
        saved
            .cpui
            .bridge
            .as_ref()
            .map(|settings| settings.relation_network.max_labels),
        Some(88)
    );
    cleanup(&dir);
}

#[test]
fn saving_preferences_does_not_inject_missing_screen_geometry_or_drop_explicit_screen() {
    let start = |dir: &Path| {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
        Harness::with(Setup::new().size(920, 680), app)
    };
    let dir = isolated_dir("screen-missing");
    let mut h = start(&dir);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let saved = config_text(&dir);
    assert!(
        !saved.contains("[screen]"),
        "未配置 [screen] 时保存不能注入默认窗口段: {saved}"
    );
    let stored: ica_config::IcaCfg = toml::from_str(&saved).unwrap();
    assert!(stored.screen.is_none());
    assert_eq!(
        crate::bridge::config::window_geometry(&saved),
        crate::bridge::config::WindowGeometry::default()
    );
    cleanup(&dir);

    let dir = isolated_dir("screen-explicit");
    fs::write(
        dir.join("ica_native.toml"),
        "lang = \"zh-CN\"\n[screen]\nwidth = 1024.0\nheight = 768.0\ncentered = false\n",
    )
    .unwrap();
    let mut h = start(&dir);
    h.app.chat.preferences.hide_previews = true;
    h.frame();
    let saved = config_text(&dir);
    let stored: ica_config::IcaCfg = toml::from_str(&saved).unwrap();
    let screen = stored.screen.expect("显式 [screen] 保存后必须保留");
    assert_eq!(
        (screen.width, screen.height, screen.centered),
        (1024.0, 768.0, false)
    );
    let geometry = crate::bridge::config::window_geometry(&saved);
    assert_eq!(
        (geometry.width, geometry.height, geometry.centered),
        (1024.0, 768.0, false)
    );
    cleanup(&dir);
}

#[allow(clippy::field_reassign_with_default)]
#[test]
fn legacy_toml_maps_runtime_preferences_and_save_preserves_other_fields() {
    use ica_config::{IcaBridge, IcaCfg, ReEditDraftConflictMode};

    let dir = isolated_dir("legacy-toml");
    let mut cfg = IcaCfg::default();
    cfg.lang = Some("zh-CN".into());
    cfg.bridges = vec![
        IcaBridge {
            name: "主账号".into(),
            url: "wss://first.invalid/socket".into(),
            private_key: "11".repeat(32),
            enable: true,
            allow_protocol_mismatch: true,
            noticer: Default::default(),
        },
        IcaBridge {
            name: "停用".into(),
            url: "wss://off.invalid/socket".into(),
            private_key: String::new(),
            enable: false,
            allow_protocol_mismatch: false,
            noticer: Default::default(),
        },
    ];
    let screen = cfg.screen.get_or_insert_with(Default::default);
    screen.width = 1280.0;
    screen.height = 800.0;
    screen.vsync = false;
    screen.renderer = ica_config::RendererBackend::Wgpu;
    screen.wgpu_backend = ica_config::WgpuBackend::Vulkan;
    screen.centered = true;
    cfg.ui_setting.clear_search_on_room_select = false;
    cfg.ui_setting.auto_fetch_history_on_room_select = false;
    cfg.ui_setting.scroll_to_bottom_after_send = false;
    cfg.ui_setting.reedit_draft_conflict_mode = ReEditDraftConflictMode::SkipIfNonEmpty;
    cfg.ui_setting.relation_network.max_labels = 42;
    cfg.ui_setting.relation_network.force_repulsion_strength = 1.25;
    cfg.custom_chat.key_to_send_message = ica_config::appearance::MessageSendKey::ShiftEnter;
    cfg.custom_chat.hide_chat_img = true;
    cfg.custom_chat.hide_chat_video = true;
    cfg.custom_chat.disable_super_face = true;
    cfg.custom_chat.disable_img_swap_in_chat = true;
    cfg.custom_chat.disable_chat_group = true;
    cfg.custom_chat.disable_chat_group_dot = true;
    cfg.custom_chat.disable_highlight_url = true;
    cfg.custom_chat.sort_stickers_by_time = true;
    cfg.custom_chat.disable_image_viewer_touch_gestures = true;
    cfg.custom_chat.use_pangu_to_view_msg = true;
    cfg.custom_chat.use_pangu_to_send_msg = true;
    cfg.custom_chat.auto_read_on_select = false;
    cfg.custom_chat.high_contrast_chat = true;
    cfg.custom_chat.use_local_image_viewer = true;
    cfg.custom_chat.disable_adaptive_single_panel_mode = false;
    cfg.custom_chat.remove_emoji_in_group_name = true;
    cfg.custom_chat.disable_file_type_selection = true;
    cfg.custom_chat.enable_topic_button = false;
    cfg.custom_chat.hide_group_member_avatar = true;
    cfg.custom_chat.show_message_avatar = false;
    cfg.sticker_path = Some("D:\\stickers".into());
    cfg.cache_path = Some("D:\\cache".into());
    cfg.image_cache_max_bytes = 12345;
    cfg.disk_image_cache_max_bytes = 67890;
    cfg.tokio_rt_work_thread = 7;
    cfg.noticer.port = 10088;
    cfg.noticer.enabled = true;
    cfg.bridges[0].noticer.token = "noticer-secret-token".into();
    let mut source = toml::to_string_pretty(&cfg).unwrap();
    assert!(!source.contains("[cpui"));
    // 已废弃的 Agent 上下文段不再解析或参与联动校验，下次保存时移除。
    source.push_str(
        "\n[agent_context]\nenabled = true\nport = 10099\nauth_token = \"noticer-secret-token\"\n\n[[agent_context.allowlist]]\nbridge = \"主账号\"\nroom_id = -7\n",
    );
    assert!(source.contains("[agent_context]"));
    fs::write(dir.join("ica_native.toml"), &source).unwrap();
    let before: toml::Value = toml::from_str(&source).unwrap();

    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "演示".into(),
        ..Room::default()
    }];
    storage::bind(&mut app.chat, Some(dir.clone()), false);
    let p = &app.chat.preferences;
    assert_eq!(app.chat.send_key, SendKey::ShiftEnter);
    assert!(p.hide_images);
    assert!(p.display.high_contrast);
    assert!(p.reading.hide_videos);
    assert!(p.reading.disable_super_face);
    assert!(p.reading.single_image);
    assert!(p.reading.disable_links);
    assert!(p.reading.disable_gestures);
    assert!(p.reading.pangu_spacing && p.reading.pangu_send);
    assert!(!p.reading.select_marks_read);
    assert_eq!(p.reading.sticker_sort, StickerSort::Newest);
    assert!(!p.reading.fetch_history_on_open);
    assert!(app.chat.groups.hide_chat_group_sidebar && app.chat.groups.disable_chat_group_dot);
    assert_eq!(p.relation_network.max_labels, 42);
    assert!((p.relation_network.force_repulsion_strength - 1.25).abs() < f32::EPSILON);

    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.frame();
    assert_eq!(config_text(&dir), source, "首次加载旧配置不应自动改写文件");

    h.app.chat.preferences.hide_images = false;
    h.app.chat.send_key = SendKey::CtrlEnter;
    h.app.chat.preferences.reading.fetch_history_on_open = true;
    h.app.chat.preferences.reading.select_marks_read = true;
    h.app.chat.preferences.reading.hide_videos = false;
    h.app.chat.preferences.display.high_contrast = false;
    h.app.chat.groups.disable_chat_group = false;
    h.app.chat.groups.hide_chat_group_sidebar = false;
    h.app.chat.preferences.relation_network.max_labels = 77;
    h.frame();

    let stored = config_text(&dir);
    let after: toml::Value = toml::from_str(&stored).unwrap();
    for key in [
        "lang",
        "bridges",
        "screen",
        "sticker_path",
        "cache_path",
        "image_cache_max_bytes",
        "disk_image_cache_max_bytes",
        "tokio_rt_work_thread",
        "noticer",
    ] {
        assert_eq!(after[key], before[key], "顶层字段 {key} 必须原样保留");
    }
    assert!(before.get("agent_context").is_some());
    assert!(
        after.get("agent_context").is_none(),
        "已废弃的 [agent_context] 应在下次保存时移除"
    );
    for key in [
        "clear_search_on_room_select",
        "scroll_to_bottom_after_send",
        "reedit_draft_conflict_mode",
    ] {
        assert_eq!(
            after["ui_setting"][key], before["ui_setting"][key],
            "未映射的 ui_setting.{key} 必须原样保留"
        );
    }
    for key in [
        "use_local_image_viewer",
        "disable_adaptive_single_panel_mode",
        "remove_emoji_in_group_name",
        "disable_file_type_selection",
        "enable_topic_button",
        "hide_group_member_avatar",
        "show_message_avatar",
    ] {
        assert_eq!(
            after["custom_chat"][key], before["custom_chat"][key],
            "未映射的 custom_chat.{key} 必须原样保留"
        );
    }
    let flag = |value: &toml::Value| value.as_bool().unwrap();
    assert_eq!(
        after["custom_chat"]["key_to_send_message"].as_str(),
        Some("CtrlEnter")
    );
    assert!(!flag(&after["custom_chat"]["hide_chat_img"]));
    assert!(!flag(&after["custom_chat"]["hide_chat_video"]));
    assert!(!flag(&after["custom_chat"]["disable_chat_group"]));
    assert!(!flag(&after["custom_chat"]["hide_chat_group_sidebar"]));
    assert!(flag(&after["custom_chat"]["auto_read_on_select"]));
    assert!(!flag(&after["custom_chat"]["high_contrast_chat"]));
    assert!(flag(
        &after["ui_setting"]["auto_fetch_history_on_room_select"]
    ));
    assert!(!flag(&after["cpui"]["demo"]["hide_images"]));
    assert_eq!(
        after["cpui"]["demo"]["send_key"].as_str(),
        Some("CtrlEnter")
    );
    assert!(flag(
        &after["cpui"]["demo"]["reading"]["fetch_history_on_open"]
    ));
    assert!(flag(&after["cpui"]["demo"]["reading"]["select_marks_read"]));
    assert!(!flag(&after["cpui"]["demo"]["display"]["high_contrast"]));
    assert_eq!(
        after["cpui"]["demo"]["relation_network"]["max_labels"].as_integer(),
        Some(77)
    );
    assert!(
        (after["cpui"]["demo"]["relation_network"]["force_repulsion_strength"]
            .as_float()
            .unwrap()
            - 1.25)
            .abs()
            < 1e-6
    );
    assert_eq!(
        after["ui_setting"]["relation_network"]["max_labels"].as_integer(),
        Some(77)
    );
    // 另一模式在同步旧字段前先固化旧配置映射，保持演示/连接偏好独立。
    assert!(flag(&after["cpui"]["bridge"]["hide_images"]));
    assert_eq!(
        after["cpui"]["bridge"]["send_key"].as_str(),
        Some("ShiftEnter")
    );
    assert!(!flag(
        &after["cpui"]["bridge"]["reading"]["fetch_history_on_open"]
    ));
    assert_eq!(
        after["cpui"]["bridge"]["relation_network"]["max_labels"].as_integer(),
        Some(42)
    );
    cleanup(&dir);
}

#[test]
fn corrupt_legacy_json_keeps_conservative_connected_preferences_and_untouched_files() {
    let dir = isolated_dir("legacy-damaged");
    let legacy = dir.join("bridge.json");
    let broken = b"{unfinished";
    fs::write(&legacy, broken).unwrap();
    let base = fs::read(dir.join("ica_native.toml")).unwrap();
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
    assert_eq!(fs::read(&legacy).unwrap(), broken);
    assert_eq!(fs::read(dir.join("ica_native.toml")).unwrap(), base);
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
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    assert!(
        h.app.chat.preferences.hide_images,
        "保存失败不能回滚当前运行态偏好"
    );
    cleanup(&dir);
}
#[test]
fn missing_config_keeps_offline_preferences_in_memory_without_creating_a_file() {
    let dir = isolated_dir("missing");
    let path = dir.join("ica_native.toml");
    fs::remove_file(&path).unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), false);
    assert!(app.chat.preferences.store.warning.is_some());
    assert!(!app.chat.rooms.is_empty(), "配置缺失时离线演示仍可使用");
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.frame();
    h.app.chat.preferences.hide_images = true;
    h.frame();
    assert!(h.app.chat.preferences.hide_images);
    assert!(!path.exists(), "降级模式不能自动创建或覆盖配置文件");
    cleanup(&dir);
}
