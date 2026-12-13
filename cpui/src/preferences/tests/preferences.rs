use super::{Alerts, SendKey, Settings, storage};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};
use std::{fs, path::PathBuf};

use crate::{
    App,
    model::{Message, Room},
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
    assert!(h.find(Role::Button, "All Chats").is_none());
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
    h.get(Role::Button, "All Chats");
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
    fs::create_dir(&path).unwrap();
    path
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
    assert!(dir.read_dir().unwrap().next().is_none());

    h.click(Role::Button, "偏好设置");
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "深色");
    h.click(Role::RadioButton, "紧凑");
    h.click(Role::RadioButton, "消息");
    h.click(Role::RadioButton, "Ctrl+Enter");
    h.click(Role::Button, "完成");
    let mut restarted = start(false);
    assert!(restarted.ctx.theme().is_dark());
    assert!(restarted.app.chat.preferences.compact);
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
    fs::remove_file(dir.join("demo.json")).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn corrupt_file_survives_edits_and_reset() {
    let dir = isolated_dir("damaged");
    let path = dir.join("demo.json");
    let broken = b"{unfinished";
    fs::write(&path, broken).unwrap();
    let mut app = App::default();
    storage::bind(&mut app.chat, Some(dir.clone()), false);
    let mut h = Harness::with(Setup::new().size(920, 680), app);
    h.app.chat.send_key = SendKey::ShiftEnter;
    h.frame();
    h.click(Role::Button, "偏好设置");
    h.click(Role::Button, "恢复默认");
    h.click(Role::Button, "完成");
    assert_eq!(fs::read(&path).unwrap(), broken);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn direct_alerts_respect_muting_and_overnight_quiet_hours() {
    let prefs = Settings {
        alerts: Alerts::Direct,
        quiet_nights: true,
        ..Settings::default()
    };
    assert!(prefs.allows_alert(false, false, 8));
    assert!(!prefs.allows_alert(true, false, 8));
    assert!(!prefs.allows_alert(false, true, 8));
    assert!(!prefs.allows_alert(false, false, 22));
    assert!(!prefs.allows_alert(false, false, 7));
}
