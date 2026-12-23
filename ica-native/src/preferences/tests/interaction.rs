use std::{fs, path::Path};

use cpui::{Key, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};

use super::super::{
    Density, Display, Font, FontAntialias, Reading, RoomListDensity, SendKey, Settings, storage,
};
use super::{config_dir, config_text};
use crate::{
    App,
    bridge::Bridge,
    model::{Chat, Room},
};

#[test]
fn cancel_reverts_preview_and_saved_send_key_only_affects_the_same_mode() {
    let config = config_dir("apply");
    let dir = config.path();
    let start = |connected| {
        let mut app = App::default();
        app.chat.rooms = vec![Room {
            id: 1,
            name: "演示".into(),
            ..Room::default()
        }];
        storage::bind(&mut app.chat, Some(dir.to_path_buf()), connected);
        Harness::with(Setup::new().size(920, 680), app)
    };
    let mut h = start(false);
    h.shortcut(Shortcut::command(','));
    h.click(Role::RadioButton, "110%");
    h.click(Role::RadioButton, "媒体");
    h.click(Role::Switch, "隐藏聊天图片");
    h.click(Role::Button, "取消");
    h.settle();
    assert_eq!(h.ctx.zoom(), 1.0);
    assert!(!h.app.chat.preferences.hide_images);
    assert_eq!(
        config_text(dir),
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
    // 从滚动区顶部开始，越过两组密度设置，保证头像开关的点击位置未被底栏覆盖。
    let theme = h.get(Role::Label, "主题").center();
    h.scroll_at(theme, 0.0, 240.0);
    h.settle();
    h.click(Role::Switch, "紧凑、纯文本和 QQ 2008 显示小头像");
    assert!(h.app.chat.preferences.reading().compact_avatars);
    h.click(Role::RadioButton, "消息");
    h.click(Role::RadioButton, "Ctrl+Enter");
    h.click(Role::Button, "完成");
    let mut restarted = start(false);
    assert!(restarted.ctx.theme().is_dark());
    assert!(restarted.app.chat.preferences.reading().density.compact());
    assert_eq!(
        restarted.app.chat.preferences.reading().room_list_density(),
        RoomListDensity::Comfortable,
        "只调整消息密度不能更改未设置过的会话列表观感"
    );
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
}

#[test]
fn opening_a_search_result_respects_the_committed_global_preference() {
    let config = config_dir("chat-list-search");
    let start = |connected| {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(config.path().to_path_buf()), connected);
        Harness::with(Setup::new().size(960, 680), app)
    };
    let mut h = start(false);
    let search = |h: &mut Harness<App>| {
        h.click(Role::TextInput, "搜索会话");
        h.type_text("邮局");
        assert!(h.find(Role::Button, "周末散步社").is_none());
    };
    let toggle = |h: &mut Harness<App>, button| {
        h.click(Role::Button, "偏好设置");
        h.settle();
        h.click(Role::RadioButton, "消息");
        h.click(Role::Switch, "打开会话后清除聊天列表搜索");
        h.click(Role::Button, button);
        h.settle();
    };

    toggle(&mut h, "取消");
    search(&mut h);
    h.click(Role::Button, "邮局·大厅");
    assert_eq!(h.app.chat.room().name, "邮局·大厅");
    assert!(
        h.find(Role::Button, "周末散步社").is_some(),
        "旧配置缺字段时开启"
    );

    toggle(&mut h, "完成");
    let mut h = start(true);
    search(&mut h);
    h.key(Key::Enter);
    assert!(h.app.chat.room().name.starts_with("邮局"));
    assert!(
        h.find(Role::Button, "周末散步社").is_none(),
        "关闭后重启及切换模式仍保留搜索词"
    );
}

#[test]
fn room_list_density_updates_its_own_preview_and_applies_separately() {
    let config = config_dir("room-list-density");
    let dir = config.path();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
    let mut h = Harness::with(Setup::new().size(680, 900), app);
    h.shortcut(Shortcut::command(','));
    h.settle();
    let pop = h.click(Role::Button, "在独立窗口中打开").open_windows[0].0;
    let both = [Window::MAIN, pop];
    h.ctx.set_windows(Window::MAIN, &both);
    h.settle();
    h.ctx.set_windows(pop, &both);
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.settle();
    let first = h.get(Role::Label, "周末小组").rect();
    let second = h.get(Role::Label, "小林").rect();
    let messages = h.get(Role::Label, "消息预览").rect();
    assert!(first.x < messages.x, "宽窗应并排展示两种预览");
    h.click(Role::RadioButton, "紧凑间距");
    h.settle();
    let short = h.get(Role::Label, "小林").rect().y - h.get(Role::Label, "周末小组").rect().y;
    assert!(short < second.y - first.y, "只改变列表行的间距");
    assert_eq!(h.get(Role::Label, "消息预览").rect().y, messages.y);
    assert_eq!(
        h.app
            .chat
            .preferences
            .committed_reading()
            .room_list_density(),
        RoomListDensity::Comfortable,
        "应用前只临时预览，不变更保存值"
    );
    h.click(Role::Button, "应用");
    let saved: ica_config::IcaCfg = toml::from_str(&config_text(dir)).unwrap();
    let applied = saved.cpui.demo.unwrap().reading;
    assert_eq!(applied.density, Density::Comfortable);
    assert_eq!(applied.room_list_density(), RoomListDensity::Compact);
    h.click(Role::RadioButton, "舒适间距");
    h.settle();
    assert_eq!(
        h.app.chat.preferences.reading().room_list_density(),
        RoomListDensity::Comfortable,
        "运行界面继续遵循临时外观草稿"
    );
    h.resize(380, 620);
    h.settle();
    h.click(Role::Button, "会话列表预览");
    h.get(Role::Label, "周末小组");
    h.click(Role::Button, "消息预览");
    h.get(Role::Label, "消息预览");
    h.click(Role::Button, "取消");
    assert_eq!(
        h.app.chat.preferences.reading().room_list_density(),
        RoomListDensity::Compact,
        "取消未应用的列表密度修改"
    );
}

#[test]
fn language_override_survives_restart_and_can_follow_the_bridge_config_again() {
    let config = config_dir("language");
    let dir = config.path();
    let start = || {
        let (mut bridge, _commands) = Bridge::simulated(1);
        bridge.lang = Some("ja-JP".into());
        let mut chat = Chat::new(Some(bridge));
        chat.rooms[0].account = 1;
        storage::bind(&mut chat, Some(dir.to_path_buf()), true);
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
}

#[test]
fn download_folder_applies_only_after_done_and_survives_restart() {
    let config = config_dir("downloads");
    let dir = config.path();
    let target = dir.join("保存位置");
    fs::create_dir(&target).unwrap();
    let start = || {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
        Harness::with(Setup::new().size(920, 1200), app)
    };
    // 用铺满窗口的偏好独立窗口，存储页顶部的下载目录整块可见。
    let open = |h: &mut Harness<App>| {
        h.shortcut(Shortcut::command(','));
        h.settle();
        let pop = h.click(Role::Button, "在独立窗口中打开").open_windows[0].0;
        let both = [Window::MAIN, pop];
        h.ctx.set_windows(Window::MAIN, &both);
        h.settle();
        h.ctx.set_windows(pop, &both);
        h.settle();
        h.click(Role::RadioButton, "存储");
        h.settle();
    };
    // 只走系统文件夹选择器：把宿主的返回值当作对话框结果交回。
    let pick = |h: &mut Harness<App>, folder: &Path| {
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
}

#[test]
fn display_theme_font_shortcuts_persist_through_restart_and_cancel() {
    let config = config_dir("appearance");
    let dir = config.path();
    let path = dir.join("ica_native.toml");
    let settings = Settings {
        send_key: SendKey::CtrlEnter,
        display: Display {
            dark: Some(true),
            font: Font::Pixels(16),
            reduce_motion: true,
            ..Display::default()
        },
        reading: Reading {
            density: Density::Compact,
            ..Reading::default()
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
        storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
        Harness::with(Setup::new().size(920, 680), app)
    };
    let mut h = start();
    assert!(h.ctx.theme().is_dark());
    let old_dark = h.ctx.theme().background;
    assert!(h.ctx.theme().font_size > 15.0);
    assert_eq!(h.app.chat.preferences.reading().density, Density::Compact);
    assert!(h.app.chat.preferences.reading().merge);
    assert!(!h.app.chat.preferences.reading().compact_avatars);
    h.shortcut(Shortcut::command(','));
    h.click(Role::RadioButton, "外观");
    h.click(Role::Button, "深色配色");
    h.settle();
    h.click(Role::MenuItem, "Winc 夜航");
    h.settle();
    assert_eq!(h.ctx.theme().background, cpui::Color::hex(0x15171c));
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
    h.click(Role::RadioButton, "字体渲染");
    let antialias = h.get(Role::ComboBox, "文字抗锯齿").center();
    h.scroll_at(antialias, 0.0, 270.0);
    h.settle();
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
}

#[test]
fn font_rendering_compares_real_glyphs_without_saving_then_applies_across_restart() {
    fn choose(h: &mut Harness<App>, name: &str) {
        h.click(Role::ComboBox, "文字抗锯齿");
        h.settle();
        h.click(Role::ListBoxOption, name);
        h.settle();
    }

    fn sample_uses_subpixel(h: &Harness<App>) -> bool {
        let sample = h
            .all(Role::Label)
            .into_iter()
            .find(|el| el.name() == Some("简体中文 · Il1 O0 · 09:45"))
            .expect("试样可由辅助技术读取")
            .rect();
        let snapshot = h.snapshot();
        let width = snapshot.width as usize;
        let x = (sample.x.ceil() as usize)..((sample.x + sample.w).floor() as usize);
        let rows = (sample.y.ceil() as usize)..((sample.y + sample.h).floor() as usize);
        rows.into_iter().any(|row| {
            snapshot.pixels[(row * width + x.start)..(row * width + x.end)]
                .iter()
                .any(|p| {
                    let (red, green, blue) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
                    red != green || green != blue
                })
        })
    }

    let config = config_dir("font-rendering");
    let dir = config.path();
    let mut cfg = ica_config::IcaCfg {
        lang: Some("zh-CN".into()),
        ..Default::default()
    };
    cfg.cpui.set(
        false,
        Settings {
            display: Display {
                font_antialias: FontAntialias::Grayscale,
                reduce_motion: true,
                ..Display::default()
            },
            ..Settings::default()
        },
    );
    fs::write(
        dir.join("ica_native.toml"),
        toml::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();
    let start = || {
        let mut app = App::default();
        storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
        Harness::with(Setup::new().size(920, 760), app)
    };
    let open_page = |h: &mut Harness<App>| {
        h.shortcut(Shortcut::command(','));
        h.click(Role::RadioButton, "字体渲染");
        h.settle();
    };
    let saved_config = config_text(dir);
    let mut h = start();
    open_page(&mut h);
    assert!(!sample_uses_subpixel(&h));
    choose(&mut h, "横向子像素 RGB");
    assert!(sample_uses_subpixel(&h), "草稿立即改变样张的实际抗锯齿");
    h.click(Role::RadioButton, "已保存设置");
    h.settle();
    assert!(!sample_uses_subpixel(&h));
    h.click(Role::RadioButton, "当前草稿");
    h.settle();
    assert!(sample_uses_subpixel(&h));
    h.click(Role::Button, "取消");
    assert_eq!(config_text(dir), saved_config);
    open_page(&mut h);
    assert!(!sample_uses_subpixel(&h), "取消后不保留子像素草稿");

    choose(&mut h, "横向子像素 RGB");
    h.click(Role::Button, "应用");
    h.settle();
    h.click(Role::RadioButton, "已保存设置");
    h.settle();
    assert!(sample_uses_subpixel(&h), "应用后对照基线也更新");
    let mut restarted = start();
    open_page(&mut restarted);
    assert!(
        sample_uses_subpixel(&restarted),
        "重启仍以保存的子像素模式绘制"
    );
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
