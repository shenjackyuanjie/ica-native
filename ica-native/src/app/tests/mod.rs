mod legacy_config;

use crate::{
    App,
    bridge::Bridge,
    ica::{BridgeEvent, IcaCommand},
    model::{Chat, Picture, Room},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

#[test]
fn default_connects_but_manual_selection_waits_and_preserves_a_failed_path_for_retry() {
    use crate::app::startup::{Startup, launch};
    let mut app = launch(&[]).unwrap();
    // 不把默认路径传给 update；测试不得实际读取用户配置。
    assert!(matches!(app.connect, Some(Startup::Pending(_))));
    let offline = launch(&["--offline".into()]).unwrap();
    assert!(
        offline.connect.is_none()
            && offline.chat.bridge.is_none()
            && !offline.chat.rooms.is_empty()
    );
    let error = launch(&["--offline".into(), "--bridge".into(), "custom.toml".into()])
        .err()
        .expect("非法参数应报错")
        .to_string();
    assert!(error.contains("用法：ica-native "), "usage: {error}");
    assert!(!error.contains("ica-cpui"), "旧二进制名不应出现在用法中");
    app.connect = Some(Startup::Welcome);
    let mut h = Harness::with(Setup::new().size(380, 480), app);
    assert!(h.app.chat.rooms.is_empty() && h.app.chat.bridge.is_none());
    assert!(h.click(Role::Button, "选择配置文件").file_dialog.is_some());
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("missing-config-{}.toml", std::process::id()));
    h.app.connect = Some(crate::app::startup::Startup::Selected(path.clone()));
    cpui::doctest::update(|control| cpui::App::update(&mut h.app, control));
    h.frame();
    h.click(Role::Button, "确认连接");
    cpui::doctest::update(|control| cpui::App::update(&mut h.app, control));
    h.frame();
    assert!(h.app.chat.bridge.is_none() && h.app.chat.rooms.is_empty());
    h.click(Role::Button, "重试连接");
    assert!(matches!(&h.app.connect, Some(crate::app::startup::Startup::Pending(p)) if p == &path));
}

#[test]
fn narrow_navigation_keeps_drafts_and_sends_only_to_the_open_room() {
    let mut h = Harness::with(Setup::new().size(920, 640), App::default());
    let first = h.app.chat.room().name.clone();
    let second = h.app.chat.rooms[1].name.clone();
    let original_len = h.app.chat.room().messages.len();
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("待补充的草稿");

    h.resize(390, 720);
    h.click(Role::Button, "返回会话列表");
    h.click(Role::Button, &second);
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("另一个会话的回复");
    h.key(Key::Enter);
    h.settle();
    let room = h.app.chat.room();
    assert_eq!(room.name, second);
    assert_eq!(room.messages.last().unwrap().text, "另一个会话的回复");
    assert!(room.draft.text.is_empty());
    assert!(h.find(Role::Label, "另一个会话的回复").is_some());

    h.click(Role::Button, "返回会话列表");
    h.click(Role::Button, &first);
    h.resize(920, 640);
    let room = h.app.chat.room();
    assert_eq!(room.name, first);
    assert_eq!(room.messages.len(), original_len);
    assert_eq!(room.draft.text, "待补充的草稿");
}

#[test]
fn loading_older_messages_preserves_the_view_until_following_live_messages_again() {
    let mut app = App::default();
    let archive = app
        .chat
        .rooms
        .iter()
        .position(|room| room.messages.len() >= 10_000)
        .expect("演示数据中有万条变高消息的会话");
    app.chat.select(archive);
    let messages = &app.chat.room().messages;
    let first = messages[0].text.clone();
    let count = messages.len();
    let mut h = Harness::with(Setup::new().size(520, 680), app);
    h.app.chat.preferences.reading.optimize_method = crate::preferences::OptimizeMethod::None;
    h.frame();
    h.scroll_at((240.0, 260.0), 0.0, -2_000_000.0);
    h.settle();
    assert_eq!(h.app.chat.room().messages.len(), count);
    let before = h.get(Role::Label, &first).rect().y;
    h.scroll_at((240.0, 260.0), 0.0, 400.0);
    h.settle();
    h.app.chat.preferences.reading.optimize_method = crate::preferences::OptimizeMethod::Scroll;
    h.frame();
    h.scroll_at((240.0, 260.0), 0.0, -400.0);
    h.settle();
    assert!(h.app.chat.room().messages.len() > count);
    let after = h.get(Role::Label, &first).rect().y;
    assert!(
        (after - before).abs() <= 1.0,
        "前插导致正文从 {before} 跳到 {after}"
    );

    h.click(Role::Button, "回到底部");
    h.settle();
    let loaded = h.app.chat.room().messages.len();
    h.click(Role::Button, "离线演示");
    h.click(Role::MenuItem, "模拟一条来信");
    h.settle();
    let room = h.app.chat.room();
    assert_eq!(room.messages.len(), loaded + 1);
    let latest = &room.messages.last().unwrap().text;
    let (_, y) = h.get(Role::Label, latest).center();
    assert!((0.0..h.only(Role::MultilineTextInput).rect().y).contains(&y));
    assert_eq!(room.unread, 0);
}

#[test]
fn narrow_folder_edit_and_account_switch_keep_same_numbered_rooms_apart() {
    let mut app = App::default();
    let room = |id, account, remote_id, name: &str, unread| Room {
        id,
        account,
        remote_id,
        name: name.into(),
        unread,
        priority: 5,
        group: remote_id < 0,
        ..Default::default()
    };
    app.chat.rooms = vec![
        room(1, 1, 3, "写作笔记", 0),
        room(2, 1, -7, "北岸读书社", 4),
        room(3, 2, -7, "南岸读书社", 9),
    ];
    app.chat.groups.apply_server(1, vec![]);
    app.chat.groups.apply_server(2, vec![]);
    let mut h = Harness::with(Setup::new().size(390, 720), app);
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("未发草稿");
    h.click(Role::Button, "返回会话列表");
    h.click(Role::Button, "编辑");
    h.click(Role::Button, "新建分组");
    h.type_text("周末共读");
    assert!(h.find(Role::CheckBox, "南岸读书社").is_none());
    h.click(Role::CheckBox, "北岸读书社");
    h.click(Role::Button, "保存");
    h.click(Role::Button, "周末共读");
    h.settle();
    let folder = h.get(Role::Button, "周末共读").rect();
    assert!(
        h.all(Role::Label).iter().any(|label| {
            let (x, y) = label.center();
            label.name() == Some("1") && folder.contains(x, y)
        }),
        "同群四条消息只计一个会话，不叠加其他账号"
    );
    assert!(h.find(Role::Button, "北岸读书社").is_some());
    assert!(h.find(Role::Button, "写作笔记").is_none());
    assert!(h.find(Role::Button, "南岸读书社").is_none());

    h.click(Role::Button, "切换账号");
    h.click(Role::MenuItem, "账号 2");
    h.settle();
    assert!(h.find(Role::Button, "周末共读").is_none());
    assert!(h.find(Role::Button, "北岸读书社").is_none());
    assert!(h.find(Role::Button, "南岸读书社").is_some());
    h.click(Role::Button, "切换账号");
    h.click(Role::MenuItem, "账号 1");
    h.click(Role::Button, "周末共读");
    h.click(Role::Button, "北岸读书社");
    assert_eq!(h.app.chat.room().id, 2);
    assert_eq!(h.app.chat.rooms[0].draft.text, "未发草稿");
    assert!(h.app.chat.rooms.iter().all(|r| r.messages.is_empty()));
}

const PHOTOS: [&[u8]; 2] = [
    include_bytes!("../demo/lake.png"),
    include_bytes!("../demo/summit.png"),
];

fn inject(app: &mut App, account: usize, name: &str, data: Value) {
    let bridge = app.chat.bridge.as_ref().unwrap();
    bridge.inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    // Harness 只执行 UI 帧，显式走宿主更新，使收包与界面失效处理和正式入口一致。
    cpui::doctest::update(|control| cpui::App::update(app, control));
}

fn photo_chat() -> (Harness<App>, Vec<UnboundedReceiver<IcaCommand>>) {
    let (bridge, mut commands) = Bridge::simulated(2);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        connect: None,
        feed: Default::default(),
        ..Default::default()
    };
    for account in [1, 2] {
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
                "roomId":-7,"roomName":"城市摄影","priority":1,"utime":1,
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
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    let h = Harness::with(Setup::new().size(960, 720), app);
    Bridge::drain_room_prefetch(&mut commands[0], -7);
    (h, commands)
}

fn switch_account(h: &mut Harness<App>, account: usize) {
    h.click(Role::Button, "切换账号");
    h.click(Role::MenuItem, &format!("QQ {account}"));
    h.settle();
    assert_eq!(h.app.chat.room().account, account);
}

#[test]
fn oversized_album_keeps_the_draft_and_sends_once_after_removing_one_image() {
    let (mut h, mut commands) = photo_chat();
    // 12 张的 Base64 本身略低于 100 MiB，加上真实媒体字段后才超过；
    // 删掉一张后仍超过旧版 9 张和 64 MiB 两个限制。用同一份合成图片避免大额分配。
    let mut source = PHOTOS[0].to_vec();
    source.resize((75 << 20) / 12 - 6, 0);
    let mut picture = Picture::local(source);
    picture.sticker = true; // 保留原始字节，不依赖并发测试中的 JPEG 质量偏好。
    let draft = &mut h.app.chat.room_mut().draft;
    assert!(draft.restore("测试图组".into(), vec![picture; 12]));
    h.frame();
    h.click(Role::Button, "发送消息");
    assert!(commands[0].try_recv().is_err(), "超限不应入队或拆发");
    assert!(h.app.chat.status.contains("100 MiB"));
    assert_eq!(h.app.chat.room().draft.text, "测试图组");
    assert_eq!(h.app.chat.room().draft.message_parts().images.len(), 12);
    h.click(Role::Button, "移除图片 1");
    h.click(Role::Button, "发送消息");
    let IcaCommand::SendMultiImageMessage {
        images, content, ..
    } = commands[0].try_recv().unwrap()
    else {
        panic!("应提交一条完整图文");
    };
    assert_eq!(images.len(), 11);
    assert_eq!(content, "测试图组");
    assert!(commands[0].try_recv().is_err());
    assert!(h.app.chat.room().draft.is_empty());

    // 回显走真实协议解析，不能只展示前九张或把其余图片误标为普通文件。
    let files: Vec<_> = (0..images.len()).map(|i| json!({
        "type":"image/png", "url":format!("data:image/png;base64,{}", STANDARD.encode([i as u8]))
    })).collect();
    inject(
        &mut h.app,
        1,
        "addMessage",
        json!([{"roomId":-7,"message":{
            "_id":"echo", "senderId":1, "username":"自己", "content":content, "files":files
        }}]),
    );
    let echo = h.app.chat.room().messages.last().unwrap();
    assert_eq!(echo.images.len(), images.len());
    assert_eq!(echo.reply_files.len(), images.len());
    assert!(echo.file.is_none());
}

#[test]
fn failed_album_returns_to_its_sender_and_retries_only_as_one_ordered_message() {
    let (mut h, mut commands) = photo_chat();
    let images = PHOTOS.map(Picture::local).into();
    assert!(h.app.chat.room_mut().draft.restore(String::new(), images));
    h.frame();
    h.click(Role::MultilineTextInput, "消息输入框");
    h.type_text("湖面和山顶");
    h.click(Role::Button, "发送消息");
    assert!(h.app.chat.room().draft.is_empty());
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::SendMultiImageMessage { .. })
    ));

    switch_account(&mut h, 2);
    Bridge::drain_room_prefetch(&mut commands[1], -7);
    h.type_text("另一账号的草稿");
    inject(
        &mut h.app,
        1,
        "commandFailed",
        json!([{"kind":"sendMultiImageMessage","roomId":-7}]),
    );
    h.frame();
    assert_eq!(h.app.chat.room().draft.text, "另一账号的草稿");
    assert!(h.find(Role::Button, "移除图片 1").is_none());

    switch_account(&mut h, 1);
    assert!(h.find(Role::Button, "移除图片 2").is_some());
    h.key(Key::Enter);
    assert!(commands[0].try_recv().is_err());
    h.click(Role::Button, "发送消息");
    let IcaCommand::SendMultiImageMessage {
        room_id,
        content,
        images,
        ..
    } = commands[0].try_recv().unwrap()
    else {
        panic!("图文重试必须使用同一条多图命令");
    };
    assert_eq!(room_id, -7);
    assert_eq!(content, "湖面和山顶");
    assert!(images.iter().map(|(_, bytes)| bytes.as_ref()).eq(PHOTOS));
    assert!(commands.iter_mut().all(|rx| rx.try_recv().is_err()));
}

#[test]
fn revoking_an_album_while_away_only_removes_the_original_accounts_tiles() {
    let (mut h, _commands) = photo_chat();
    let files = PHOTOS.map(|bytes| {
        json!({
            "type":"image", "url":format!("data:image/png;base64,{}", STANDARD.encode(bytes))
        })
    });
    for account in [1, 2] {
        inject(
            &mut h.app,
            account,
            "addMessage",
            json!([{"roomId":-7,"message":{
                "_id":"album", "senderId":3, "username":"旅人", "time":1_700_000_000,
                "content":format!("风光 {account}"), "files":files
            }}]),
        );
    }
    h.frame();
    h.settle();
    assert!(h.find(Role::Image, "消息图片 2/2").is_some());
    switch_account(&mut h, 2);
    inject(&mut h.app, 1, "deleteMessage", json!(["album"]));
    h.frame();
    h.settle();
    assert!(h.find(Role::Label, "风光 2").is_some());
    assert!(h.find(Role::Image, "消息图片 2/2").is_some());
    switch_account(&mut h, 1);
    assert!(h.find(Role::Label, "风光 1").is_none());
    assert!(h.all(Role::Image).is_empty());
    assert!(
        h.all(Role::Label)
            .iter()
            .any(|label| label.name() == Some("消息已撤回"))
    );
}

#[test]
fn ctrl_q_quits_completely_even_when_closing_the_main_window_stays_in_tray() {
    let app = App::default();
    // 默认关闭「关窗即退出」：点 X 隐藏到托盘，但 Ctrl+Q 必须结束整个应用。
    assert!(!app.chat.preferences.committed_reading().quit_on_close);
    let mut h = Harness::with(Setup::new().size(920, 640), app);
    assert!(h.shortcut(Shortcut::command('q')).quit);
}

#[test]
fn tray_hidden_update_driver_can_still_send_through_in_process_noticer() {
    use crate::bridge::noticer::NoticerStatus;
    use ica_config::{IcaBridge, IcaCfg, NoticerBridgeConfig, NoticerRoom};
    use std::collections::BTreeMap;
    use std::time::Duration;

    // 模拟托盘隐藏后的运行方式：不绘制任何 UI 帧，只有 App::update/waker 推进事件应用。
    // Noticer 通过共享网关把发送命令交到当前代际句柄，回执与界面绘制无关。
    let (mut bridge, mut commands) = Bridge::simulated(1);
    let mut cfg = IcaCfg::default();
    cfg.noticer.enabled = true;
    cfg.noticer.port = 0;
    cfg.bridges.push(IcaBridge {
        name: "main".into(),
        url: "wss://example.invalid".into(),
        private_key: "00".repeat(32),
        enable: true,
        allow_protocol_mismatch: false,
        noticer: NoticerBridgeConfig {
            token: "tray-token".into(),
            allow_direct: true,
            rooms: BTreeMap::from([(
                "notice".to_string(),
                NoticerRoom {
                    room_id: -7,
                    description: String::new(),
                },
            )]),
        },
    });
    let connections = [crate::bridge::config::Connection {
        name: "1".into(),
        key: "main".into(),
        label: "main".into(),
        url: "wss://example.invalid".into(),
        private_key: "00".repeat(32),
        enable: true,
        allow_protocol_mismatch: false,
    }];
    bridge.start_noticer_for_test(&cfg, &connections);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        connect: None,
        ..Default::default()
    };
    inject(&mut app, 1, "authSucceed", Value::Null);
    inject(&mut app, 1, "onlineData", json!([{"uin":1,"online":true}]));
    inject(
        &mut app,
        1,
        "setAllRooms",
        json!([[{
            "roomId":-7,"roomName":"示例群","index":0,"unreadCount":0,
            "priority":1,"utime":1,"lastMessage":{}
        }]]),
    );
    let mut port = None;
    for _ in 0..300 {
        match app.chat.bridge.as_ref().unwrap().noticer_status() {
            NoticerStatus::Running { port: bound, .. } => {
                port = Some(bound);
                break;
            }
            NoticerStatus::Failed(error) | NoticerStatus::InvalidConfig(error) => {
                panic!("Noticer 未启动: {error}")
            }
            NoticerStatus::Starting | NoticerStatus::Disabled => {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    let port = port.expect("Noticer 应在回环端口监听");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (status, body) = runtime.block_on(async {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://127.0.0.1:{port}/v1/send");
        let request = async {
            client
                .post(&url)
                .bearer_auth("tray-token")
                .json(&json!({"room": "notice", "message": "托盘隐藏仍可发送"}))
                .send()
                .await
                .unwrap()
        };
        let answer = async {
            loop {
                let command = commands[0].recv().await.expect("Noticer 应提交发送命令");
                // 选中会话触发的历史拉取等普通命令先跳过。
                if let IcaCommand::SendNoticerMessage {
                    payload, result_tx, ..
                } = command
                {
                    assert_eq!(payload.room_id, -7);
                    assert_eq!(payload.content, "托盘隐藏仍可发送");
                    result_tx.send(Ok(())).unwrap();
                    break;
                }
            }
        };
        let (response, ()) = tokio::join!(request, answer);
        let status = response.status();
        let body = response.json::<Value>().await.unwrap();
        (status, body)
    });
    assert_eq!(status, reqwest::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["room"], "notice");
}
