//! 注销只清理连接快照对应的账号记录，不按当前文件序号误删。

use super::{Account, Snapshot, clear_account, logout, snapshot};
use crate::{
    App,
    bridge::{self, Bridge},
    ica::{BridgeEvent, IcaCommand},
    model::Chat,
};
use cpui_test::{Harness, Role, Setup};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use tokio::sync::mpsc::UnboundedReceiver;

const KEY_ONE: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const KEY_TWO: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const KEY_CHANGED: &str = "3333333333333333333333333333333333333333333333333333333333333333";

fn block(name: &str, url: &str, key: &str, enable: bool) -> String {
    format!(
        "[[bridges]]\nname = \"{name}\"\nurl = \"{url}\"\nprivate_key = \"{key}\"\nenable = {enable}\n\n"
    )
}

fn header() -> &'static str {
    "lang = \"zh-CN\"\n\n"
}

fn footer() -> &'static str {
    "[screen]\nwidth = 1200.0\nheight = 800.0\ncentered = false\n\n[cpui.bridge]\nhide_images = true\n"
}

fn sample(extra_disabled: bool) -> String {
    let disabled = if extra_disabled {
        block("停用", "wss://off.invalid", "", false)
    } else {
        String::new()
    };
    format!(
        "{}{disabled}{}{}{}",
        header(),
        block("主账号", "wss://first.invalid/socket", KEY_ONE, true),
        block("次账号", "wss://second.invalid/socket", KEY_TWO, true),
        footer(),
    )
}

/// 外部把两份账号条目调换顺序后的同一份配置。
fn reordered() -> String {
    format!(
        "{}{}{}{}",
        header(),
        block("次账号", "wss://second.invalid/socket", KEY_TWO, true),
        block("主账号", "wss://first.invalid/socket", KEY_ONE, true),
        footer(),
    )
}

fn prints(source: &str) -> Vec<String> {
    Snapshot::from_source(source).unwrap().entries
}

fn isolated(case: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("account-{case}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn clearing_uses_the_bound_entry_fingerprint_not_the_current_order() {
    let base = sample(false);
    let bound = prints(&base);
    assert_eq!(bound.len(), 2);
    // 连接时账号 1 = 主账号(KEY_ONE)，账号 2 = 次账号(KEY_TWO)。
    let config = bridge::config::parse(&clear_account(&base, &bound[0]).unwrap()).unwrap();
    assert_eq!(config.bridges.len(), 1);
    assert_eq!(config.bridges[0].private_key, KEY_TWO);
    assert_eq!(config.cfg.lang.as_deref(), Some("zh-CN"));
    let config = bridge::config::parse(&clear_account(&base, &bound[1]).unwrap()).unwrap();
    assert_eq!(config.bridges.len(), 1);
    assert_eq!(config.bridges[0].private_key, KEY_ONE);

    // 启动后外部把条目调换成 次账号,主账号：再注销账号 1 仍精准清掉主账号的条目。
    let swapped = reordered();
    let updated = clear_account(&swapped, &bound[0]).unwrap();
    let table: toml::Table = updated.parse().unwrap();
    let bridges = table["bridges"].as_array().unwrap();
    assert_eq!(bridges.len(), 2);
    assert_eq!(bridges[0]["private_key"].as_str(), Some(KEY_TWO));
    assert_eq!(bridges[0]["enable"].as_bool(), Some(true));
    assert_eq!(
        bridges[1]["url"].as_str(),
        Some("wss://first.invalid/socket")
    );
    assert_eq!(bridges[1]["private_key"].as_str(), Some(""));
    assert_eq!(bridges[1]["enable"].as_bool(), Some(false));
    let config = bridge::config::parse(&updated).unwrap();
    assert_eq!(config.bridges.len(), 1);
    assert_eq!(config.bridges[0].private_key, KEY_TWO);
    let screen = config
        .cfg
        .screen
        .as_ref()
        .expect("注销应保留 [screen] 几何");
    assert_eq!(
        (screen.width, screen.height, screen.centered),
        (1200.0, 800.0, false)
    );
    assert_eq!(
        config.cfg.cpui.bridge.as_ref().map(|s| s.hide_images),
        Some(true)
    );

    // 外部把目标账号的私钥换掉后指纹不再匹配：拒绝，且不碰其它账号。
    let changed = base.replace(KEY_ONE, KEY_CHANGED);
    assert!(clear_account(&changed, &bound[0]).is_err());
    // 配置里出现两份完全相同的目标凭据时无法确定是哪一条：拒绝。
    let duplicated = format!(
        "{}{}{}{}",
        header(),
        block("主账号", "wss://first.invalid/socket", KEY_ONE, true),
        block("主账号", "wss://first.invalid/socket", KEY_ONE, true),
        footer(),
    );
    assert!(clear_account(&duplicated, &bound[0]).is_err());
    assert!(clear_account(&base, "未知指纹").is_err());
    assert!(clear_account("[bridges\n", &bound[0]).is_err());
}

#[test]
fn snapshot_skips_disabled_entries_and_refuses_to_bind_after_external_change() {
    let with_disabled = sample(true);
    let bound = prints(&with_disabled);
    assert_eq!(bound.len(), 2, "停用条目不参与账号编号");
    let updated = clear_account(&with_disabled, &bound[1]).unwrap();
    let config = bridge::config::parse(&updated).unwrap();
    assert_eq!(config.bridges.len(), 1);
    assert_eq!(config.bridges[0].private_key, KEY_ONE);

    let dir = isolated("bind");
    let path = dir.join("bridge.toml");
    fs::write(&path, sample(false)).unwrap();
    let stale = snapshot(&path).unwrap();
    // 连接期间文件被外部改写：快照失效，账号保持未绑定，注销会拒绝。
    fs::write(&path, reordered()).unwrap();
    let mut account = Account::default();
    account.bind_snapshot(path.clone(), Ok(stale));
    assert!(account.fingerprint(1).is_none());
    // 绑定成功时指纹与连接时的启用顺序一致。
    let mut account = Account::default();
    account.bind_snapshot(path.clone(), snapshot(&path));
    let mut again = Account::default();
    again.bind_snapshot(path.clone(), snapshot(&path));
    assert!(account.fingerprint(1).is_some());
    assert_eq!(account.fingerprint(1), again.fingerprint(1));
    assert_ne!(account.fingerprint(1), account.fingerprint(2));
    assert!(account.fingerprint(0).is_none() && account.fingerprint(3).is_none());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn logout_rewrites_only_the_bound_account_and_reports_remaining_accounts() {
    let dir = isolated("file");
    let path = dir.join("bridge.toml");
    let original = sample(false);
    fs::write(&path, &original).unwrap();
    let bound = prints(&original);
    assert!(logout(&path, "未知指纹").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    assert_eq!(logout(&path, &bound[0]).unwrap(), 1);
    let stored = fs::read_to_string(&path).unwrap();
    assert!(!stored.contains(KEY_ONE), "被注销账号的私钥必须从磁盘移除");
    assert!(stored.contains(KEY_TWO), "其他账号的登录记录保持不变");
    let config = bridge::config::parse(&stored).unwrap();
    assert_eq!(config.bridges.len(), 1);
    assert_eq!(config.bridges[0].label, "次账号");
    let screen = config
        .cfg
        .screen
        .as_ref()
        .expect("注销应保留 [screen] 几何");
    assert_eq!((screen.width, screen.height), (1200.0, 800.0));
    let table: toml::Table = stored.parse().unwrap();
    assert_eq!(
        table["screen"]["width"].as_float(),
        Some(1200.0),
        "注销必须保留其它顶层段"
    );
    assert_eq!(
        table["cpui"]["bridge"]["hide_images"].as_bool(),
        Some(true),
        "注销必须保留新建的 [cpui] 段"
    );
    assert_eq!(
        table["lang"].as_str(),
        Some("zh-CN"),
        "注销必须保留其它顶层字段"
    );

    // 注销最后一个账号：凭据全部清除，剩余启用数为 0，宿主据此回启动页。
    let last = prints(&stored);
    assert_eq!(last.len(), 1);
    assert_eq!(logout(&path, &last[0]).unwrap(), 0);
    let stored = fs::read_to_string(&path).unwrap();
    assert!(!stored.contains(KEY_TWO));
    let table: toml::Table = stored.parse().unwrap();
    let enabled = table["bridges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry.get("enable").and_then(toml::Value::as_bool) == Some(true))
        .count();
    assert_eq!(enabled, 0);
    assert!(bridge::config::parse(&stored).is_err());
    fs::remove_dir_all(&dir).unwrap();
}

fn inject(app: &mut App, account: usize, name: &str, data: Value) {
    let bridge = app.chat.bridge.as_ref().unwrap();
    bridge.inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    cpui::doctest::update(|control| cpui::App::update(app, control));
}

fn connected(
    accounts: usize,
    path: &std::path::Path,
) -> (Harness<App>, Vec<UnboundedReceiver<IcaCommand>>) {
    let (bridge, commands) = Bridge::simulated(accounts);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    app.account
        .bind_snapshot(path.to_path_buf(), snapshot(path));
    for account in 1..=accounts {
        inject(
            &mut app,
            account,
            "onlineData",
            json!([{"uin":account,"online":true}]),
        );
        inject(
            &mut app,
            account,
            "setAllRooms",
            json!([[{
                "roomId":-7,"roomName":format!("房间{account}"),"priority":1,"utime":1,
                "index":0,"unreadCount":0,"lastMessage":{}
            }]]),
        );
        inject(
            &mut app,
            account,
            "setMessages",
            json!([{"roomId":-7,"messages":[]}]),
        );
    }
    // 接收端随用例存活，避免模拟命令通道提前断开。
    let harness = Harness::with(Setup::new().size(960, 720), app);
    (harness, commands)
}

#[test]
fn logging_out_the_last_account_returns_to_the_welcome_page_instead_of_reconnecting() {
    let dir = isolated("last");
    let path = dir.join("bridge.toml");
    fs::write(
        &path,
        format!(
            "{}{}{}",
            header(),
            block("主账号", "wss://first.invalid/socket", KEY_ONE, true),
            footer()
        ),
    )
    .unwrap();
    let (mut h, _commands) = connected(1, &path);
    assert_eq!(h.app.chat.room().account, 1);
    h.click(Role::Button, "账号菜单");
    h.click(Role::MenuItem, "注销当前账号…");
    h.settle();
    h.click(Role::Button, "注销账号");
    let stored = fs::read_to_string(&path).unwrap();
    assert!(!stored.contains(KEY_ONE));
    assert!(matches!(
        h.app.connect,
        Some(crate::app::startup::Startup::Welcome)
    ));
    assert!(h.app.chat.bridge.is_none() && h.app.chat.rooms.is_empty());
    // 启动页不再自动尝试连接全禁用配置。
    h.settle();
    assert!(matches!(
        h.app.connect,
        Some(crate::app::startup::Startup::Welcome)
    ));
    h.get(Role::Button, "选择配置文件");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn logging_out_preserves_the_viewer_geometry_and_other_account() {
    let dir = isolated("viewer");
    let path = dir.join("bridge.toml");
    fs::write(&path, sample(false)).unwrap();
    let (mut h, _commands) = connected(2, &path);
    h.app.chat.room_mut().messages.push(crate::model::Message {
        id: 10,
        images: vec![crate::model::Picture::local(
            include_bytes!("../../demo/lake.png").as_slice(),
        )],
        ..Default::default()
    });
    h.settle();
    let window = h.click(Role::Image, "消息图片").open_windows[0].0;
    // 配置中的「隐藏聊天图片」生效前打开查看器；仍须保留这项独立偏好。
    let loaded = bridge::config::from_source(&path, fs::read_to_string(&path).unwrap()).unwrap();
    crate::preferences::load_connected(&mut h.app.chat, loaded.store, loaded.source, true);
    h.app.account.request_logout(1);
    h.settle();
    // 模拟独立查看器在确认注销前最后一次正常帧和最大化帧。
    let image = h.app.chat.viewer.get_mut(window).unwrap();
    image.remember_window(1000.0, 720.0, false);
    image.remember_window(1920.0, 1040.0, true);
    let expected = image.window_state();
    h.click(Role::Button, "注销账号");
    let loaded = bridge::config::from_source(&path, fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(loaded.cfg.cpui.viewer, Some(expected));
    assert!(!loaded.source.contains(KEY_ONE));
    assert_eq!(loaded.bridges.len(), 1);
    assert_eq!(loaded.bridges[0].private_key, KEY_TWO);
    let screen = loaded.cfg.screen.unwrap();
    assert_eq!(
        (screen.width, screen.height, screen.centered),
        (1200.0, 800.0, false)
    );
    assert!(loaded.cfg.cpui.bridge.unwrap().hide_images);
    fs::remove_dir_all(&dir).unwrap();
}
