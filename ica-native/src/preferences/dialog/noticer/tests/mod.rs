//! 只使用临时配置和模拟 Bridge，所有请求只在本机回环。
use crate::{
    App,
    bridge::{Bridge, noticer::NoticerStatus},
    model::{Chat, Room},
    preferences,
};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};
use ica_config::{IcaBridge, IcaCfg};
use std::{
    fs,
    time::{Duration, Instant},
};

type Receivers = Vec<tokio::sync::mpsc::UnboundedReceiver<crate::ica::IcaCommand>>;

fn fixture() -> (tempfile::TempDir, Harness<App>, Receivers) {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = IcaCfg::default();
    cfg.noticer.port = 0;
    for name in ["disabled", "first", "second"] {
        let mut bridge = IcaBridge {
            name: name.into(),
            url: "ws://example.invalid".into(),
            private_key: "00".repeat(32),
            enable: name != "disabled",
            allow_protocol_mismatch: false,
            noticer: Default::default(),
        };
        if name != "second" {
            bridge.noticer.token = format!("test-{name}");
        }
        cfg.bridges.push(bridge);
    }
    fs::write(
        dir.path().join(ica_config::DEFAULT_CFG_PATH),
        toml::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();
    let (bridge, commands) = Bridge::simulated(2);
    bridge.gateway.set_key(1, "first".into());
    bridge.gateway.set_key(2, "second".into());
    let mut chat = Chat::new(Some(bridge));
    chat.rooms = vec![Room {
        id: 1,
        account: 2,
        remote_id: -42,
        group: true,
        name: "测试会话".into(),
        ..Default::default()
    }];
    preferences::bind_storage(&mut chat, Some(dir.path().to_owned()), true);
    let app = App {
        chat,
        connect: None,
        ..Default::default()
    };
    let h = Harness::with(Setup::new().size(1280, 1000), app);
    (dir, h, commands)
}

fn open_settings(h: &mut Harness<App>) {
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "Noticer");
    h.settle();
}

fn status(h: &Harness<App>) -> NoticerStatus {
    h.app.chat.bridge.as_ref().unwrap().noticer_status()
}

#[test]
fn apply_binds_only_enabled_accounts_and_external_edits_keep_the_running_service() {
    let (dir, mut h, _commands) = fixture();
    open_settings(&mut h);
    let path = dir.path().join(ica_config::DEFAULT_CFG_PATH);
    h.click(Role::Switch, "启用 Noticer");
    h.click(Role::RadioButton, "账号与房间");
    h.settle();
    h.click(Role::Button, "生成令牌");
    h.click(Role::Button, "确认生成");
    assert_eq!(status(&h), NoticerStatus::Disabled);
    h.click(Role::Button, "应用");
    let until = Instant::now() + Duration::from_secs(3);
    while matches!(status(&h), NoticerStatus::Starting) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let running = status(&h);
    assert!(matches!(running,NoticerStatus::Running{port,..} if port>0));
    let source = fs::read_to_string(&path).unwrap();
    let cfg: IcaCfg = toml::from_str(&source).unwrap();
    assert!(cfg.noticer.enabled);
    assert_eq!(cfg.bridges[0].noticer.token, "test-disabled");
    assert_eq!(cfg.bridges[1].noticer.token, "test-first");
    assert!(cfg.bridges[1].noticer.allow_direct);
    assert!(!cfg.bridges[2].noticer.allow_direct);
    assert!(cfg.bridges[2].noticer.effective_token().is_some());
    h.click(Role::RadioButton, "服务");
    h.settle();
    assert!(h.click(Role::Button, "复制客户端配置").clipboard.is_none());
    let copied = h.click(Role::Button, "确认复制配置").clipboard.unwrap();
    let client = copied.parse::<toml::Table>().unwrap();
    // 失败信息也不应展开生成的令牌或整份配置。
    let same_token = client["noticer"]["bridges"]["bridge2"]["token"].as_str()
        == cfg.bridges[2].noticer.effective_token();
    assert!(same_token);
    assert!(!copied.contains("test-first") && !copied.contains("private_key"));
    let external = format!("{source}\n# 外部修改\n");
    fs::write(&path, &external).unwrap();
    h.click(Role::Switch, "启用 Noticer");
    h.click(Role::Button, "完成");
    h.settle();
    assert!(h.app.chat.preferences.editor.is_some());
    let untouched = fs::read_to_string(path).unwrap() == external;
    assert!(untouched);
    assert_eq!(status(&h), running);
    h.click(Role::Button, "取消");
    assert_eq!(status(&h), running);
}

#[test]
fn invalid_limits_never_apply_and_popped_panel_preserves_the_same_draft() {
    let (dir, mut h, _commands) = fixture();
    open_settings(&mut h);
    let path = dir.path().join(ica_config::DEFAULT_CFG_PATH);
    let original = fs::read(&path).unwrap();
    h.click(Role::Switch, "启用 Noticer");
    let pop = h.click(Role::Button, "在独立窗口中打开").open_windows[0].0;
    let windows = [cpui::Window::MAIN, pop];
    h.ctx.set_windows(cpui::Window::MAIN, &windows);
    h.settle();
    h.ctx.set_windows(pop, &windows);
    h.settle();
    h.click(Role::RadioButton, "高级");
    h.settle();
    h.click(Role::SpinButton, "单图上限（字节）");
    h.shortcut(Shortcut::command('a'));
    h.type_text("67108864");
    h.key(Key::Enter);
    h.settle();
    h.click(Role::Button, "完成");
    assert_eq!(status(&h), NoticerStatus::Disabled);
    assert!(fs::read(&path).unwrap() == original);
    h.get(Role::Button, "应用");
    h.resize(380, 620);
    h.settle();
    let input = h.get(Role::SpinButton, "发送超时（秒）").rect();
    assert!(input.x >= 0. && input.x + input.w <= 380.);
}

#[test]
fn room_menu_prefills_the_bound_account_and_only_confirmed_tests_enqueue() {
    use crate::ica::{BridgeEvent, IcaCommand};
    use serde_json::json;
    let (dir, mut h, mut commands) = fixture();
    h.settle();
    let hit = h
        .all(Role::Button)
        .into_iter()
        .find(|button| button.name() == Some("测试会话") && button.rect().w > 140.0)
        .expect("会话列表行")
        .center();
    h.secondary_click_at(hit);
    h.settle();
    h.click(Role::MenuItem, "添加到 Noticer 白名单");
    h.settle();
    assert_eq!(
        h.get(Role::TextInput, "房间别名").node.value(),
        Some("测试会话")
    );
    h.click(Role::Button, "生成令牌");
    h.click(Role::Button, "确认生成");
    h.click(Role::Button, "确认房间");
    h.click(Role::RadioButton, "服务");
    h.click(Role::Switch, "启用 Noticer");
    let bridge = h.app.chat.bridge.as_ref().unwrap();
    for (event, payload) in [
        ("authSucceed", json!([])),
        ("onlineData", json!([{"uin":2,"online":true}])),
        ("setAllRooms", json!([[{"roomId":-42}]])),
    ] {
        bridge
            .gateway
            .observe(2, &BridgeEvent::from_protocol("2", event, payload));
    }
    h.click(Role::Button, "应用");
    let until = Instant::now() + Duration::from_secs(3);
    while matches!(status(&h), NoticerStatus::Starting) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let cfg: IcaCfg =
        toml::from_str(&fs::read_to_string(dir.path().join(ica_config::DEFAULT_CFG_PATH)).unwrap())
            .unwrap();
    assert!(cfg.bridges[1].noticer.rooms.is_empty());
    assert_eq!(cfg.bridges[2].noticer.rooms["测试会话"].room_id, -42);
    h.settle();
    h.click(Role::ComboBox, "通知目标房间");
    h.settle();
    h.click(Role::ListBoxOption, "测试会话");
    h.settle();
    h.click(Role::Button, "发送测试通知");
    h.click(Role::Button, "取消操作");
    assert!(commands.iter_mut().all(|rx| rx.try_recv().is_err()));
    h.click(Role::Button, "发送测试通知");
    h.click(Role::Button, "确认发送测试通知");
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(IcaCommand::SendNoticerMessage { payload, result_tx }) = commands[1].try_recv() {
            assert_eq!(payload.room_id, -42);
            result_tx.send(Ok(())).unwrap();
            break;
        }
        assert!(Instant::now() < until, "确认后应进入所属账号的命令队列");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(commands.iter_mut().all(|rx| rx.try_recv().is_err()));
}
