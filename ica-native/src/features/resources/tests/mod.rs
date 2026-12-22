//! 只通过内存命令通道与合成事件验证列表、提交与分页规则。

use super::*;
use crate::App;
use crate::bridge::Bridge;
use crate::features::resources::browse::FlashTarget;
use crate::features::resources::requests::{Kind, State};
use crate::ica::{BridgeEvent, IcaCommand};
use cpui_test::{Harness, Role, Setup};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{atomic::Ordering, mpsc};
use tokio::sync::{mpsc::UnboundedReceiver, oneshot};

fn pump(chat: &mut Chat) {
    let mut bridge = chat.bridge.take().expect("夹具保留连接");
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    chat.bridge = Some(bridge);
    chat.route_updates();
}

fn inject(chat: &mut Chat, account: usize, name: &str, data: Value) {
    chat.bridge
        .as_ref()
        .expect("夹具保留连接")
        .inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    pump(chat);
}

/// 两个已确认身份的账号；命令通道返回时顺序与账号一致。
fn fixture() -> (Chat, Vec<UnboundedReceiver<IcaCommand>>) {
    let (bridge, mut commands) = Bridge::simulated(2);
    let mut chat = Chat::new(Some(bridge));
    for account in [1, 2] {
        inject(
            &mut chat,
            account,
            "onlineData",
            json!([{"uin": 100 + account, "online": true}]),
        );
        inject(
            &mut chat,
            account,
            "setAllRooms",
            json!([[{
                "roomId": -7,
                "roomName": "示例群",
                "priority": 3,
                "index": 0,
                "utime": 1,
                "unreadCount": 0,
                "lastMessage": {}
            }]]),
        );
    }
    for rx in &mut commands {
        while rx.try_recv().is_ok() {}
    }
    (chat, commands)
}

fn open_tool(h: &mut Harness<App>, entry: &str) {
    h.click(Role::Button, "选项");
    h.click(Role::MenuItem, entry);
}

fn resource_commands(channel: &mut UnboundedReceiver<IcaCommand>) -> Vec<IcaCommand> {
    std::iter::from_fn(|| channel.try_recv().ok())
        .filter(|command| {
            matches!(
                command,
                IcaCommand::GetSystemMsg
                    | IcaCommand::HandleRequest { .. }
                    | IcaCommand::QueryResource { .. }
            )
        })
        .collect()
}

fn favorite_first_page(
    channel: &mut UnboundedReceiver<IcaCommand>,
) -> oneshot::Sender<Result<Value, String>> {
    let mut sent = resource_commands(channel).into_iter();
    let Some(IcaCommand::QueryResource {
        event,
        request,
        result_tx,
    }) = sent.next()
    else {
        panic!("打开 QQ 收藏应读取绑定账号的首页");
    };
    assert_eq!(event, "favoritesRequest");
    assert_eq!(request["action"], "list");
    assert_eq!(request["options"]["start_pos"], 0);
    assert!(sent.next().is_none(), "只应读取一次首页");
    result_tx
}

#[test]
fn opening_favorites_refreshes_once_per_window_and_bound_account() {
    let (mut chat, mut commands) = fixture();
    let room = |account| {
        chat.rooms
            .iter()
            .position(|room| room.account == account)
            .unwrap()
    };
    let (first, second) = (room(1), room(2));
    chat.select(first);
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    let child = Tool::Favorites.window();
    open_tool(&mut h, "QQ 收藏");
    let reply = favorite_first_page(&mut commands[0]);
    assert!(resource_commands(&mut commands[1]).is_empty());

    h.ctx.set_windows(child, &[Window::MAIN, child]);
    h.settle();
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN, child]);
    h.settle();
    open_tool(&mut h, "QQ 收藏");
    assert!(
        resource_commands(&mut commands[0]).is_empty(),
        "查询在途、重绘或再次唤起不能重发"
    );
    reply
        .send(Ok(
            json!({"collection_list": [{"cid": "first", "status": 1, "type": 1}]}),
        ))
        .unwrap();
    h.ctx.set_windows(child, &[Window::MAIN, child]);
    h.settle();
    assert_eq!(h.app.chat.resources.favorites.favorites[0].cid, "first");

    h.click(Role::Button, "新建收藏");
    h.app.chat.resources.favorites.draft.text = "未提交的草稿".into();
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN, child]);
    h.settle();
    open_tool(&mut h, "QQ 收藏");
    assert!(
        resource_commands(&mut commands[0]).is_empty(),
        "同账号再次唤起不刷新"
    );
    assert_eq!(h.app.chat.resources.favorites.draft.text, "未提交的草稿");

    assert!(cpui::App::close_requested(&mut h.app, child));
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
    open_tool(&mut h, "QQ 收藏");
    let old = favorite_first_page(&mut commands[0]);
    assert!(h.app.chat.resources.favorites.draft.text.is_empty());

    h.app.chat.select(second);
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN, child]);
    h.settle();
    open_tool(&mut h, "QQ 收藏");
    favorite_first_page(&mut commands[1])
        .send(Ok(
            json!({"collection_list": [{"cid": "second", "status": 1, "type": 1}]}),
        ))
        .unwrap();
    assert!(resource_commands(&mut commands[0]).is_empty());
    assert!(
        old.send(Ok(json!({"collection_list": []}))).is_err(),
        "改绑不能接收旧账号回执"
    );
    h.ctx.set_windows(child, &[Window::MAIN, child]);
    h.settle();
    assert_eq!(h.app.chat.resources.favorites.favorites[0].cid, "second");
}

#[test]
fn disconnected_favorites_refresh_once_only_for_the_original_login() {
    let (mut chat, mut commands) = fixture();
    let first = chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .unwrap();
    let second = chat
        .rooms
        .iter()
        .position(|room| room.account == 2)
        .unwrap();
    chat.select(first);
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    let window = Tool::Favorites.window();
    open_tool(&mut h, "QQ 收藏");
    favorite_first_page(&mut commands[0])
        .send(Ok(
            json!({"collection_list":[{"cid":"old","status":1,"type":1}]}),
        ))
        .unwrap();
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.settle();
    assert_eq!(h.app.chat.resources.favorites.favorites[0].cid, "old");
    h.click(Role::Button, "读取／刷新收藏");
    let stale_reply = favorite_first_page(&mut commands[0]);
    h.app.chat.select(second);

    inject(&mut h.app.chat, 1, "socketDisconnected", Value::Null);
    h.settle();
    assert!(h.app.chat.resources.favorites.favorites.is_empty());
    assert!(stale_reply.send(Ok(json!({"collection_list":[]}))).is_err());
    inject(&mut h.app.chat, 1, "authSucceed", Value::Null);
    h.settle();
    assert!(h.app.chat.resources.favorites.owner().is_none());
    assert!(
        commands
            .iter_mut()
            .all(|rx| resource_commands(rx).is_empty())
    );

    inject(
        &mut h.app.chat,
        1,
        "onlineData",
        json!([{"uin":101,"online":true}]),
    );
    h.settle();
    favorite_first_page(&mut commands[0])
        .send(Ok(
            json!({"collection_list":[{"cid":"fresh","status":1,"type":1}]}),
        ))
        .unwrap();
    h.settle();
    assert_eq!(h.app.chat.resources.favorites.favorites[0].cid, "fresh");
    assert!(
        commands
            .iter_mut()
            .all(|rx| resource_commands(rx).is_empty())
    );

    inject(&mut h.app.chat, 1, "socketDisconnected", Value::Null);
    // 用新连接的同序号模拟换号：不依赖旧连接主动送达注销重置。
    let (bridge, mut replacements) = Bridge::simulated(1);
    h.app.chat.bridge = Some(bridge);
    inject(
        &mut h.app.chat,
        1,
        "onlineData",
        json!([{"uin":201,"online":true}]),
    );
    h.settle();
    assert_eq!(h.app.chat.account_uid(1), Some(201));
    assert!(h.app.chat.resources.favorites.owner().is_none());
    assert!(h.app.chat.resources.favorites.favorites.is_empty());
    assert!(resource_commands(&mut replacements[0]).is_empty());
}

#[test]
fn opening_requests_refreshes_all_connected_accounts_and_skips_in_flight_accounts() {
    let (chat, mut commands) = fixture();
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    let child = Tool::Requests.window();
    open_tool(&mut h, "验证请求");
    for channel in &mut commands {
        assert!(matches!(
            resource_commands(channel).as_slice(),
            [IcaCommand::GetSystemMsg]
        ));
    }
    h.ctx.set_windows(child, &[Window::MAIN, child]);
    h.settle();
    h.click(Role::Button, "刷新验证消息");
    assert!(
        commands
            .iter_mut()
            .all(|channel| resource_commands(channel).is_empty())
    );

    inject(
        &mut h.app.chat,
        1,
        "setSystemMessages",
        json!([[{"flag":"待确认","request_type":"friend","user_id":42,"nickname":"示例"}]]),
    );
    h.settle();
    h.get(Role::Button, "同意");
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN, child]);
    h.settle();
    open_tool(&mut h, "验证请求");
    assert!(
        commands
            .iter_mut()
            .all(|channel| resource_commands(channel).is_empty()),
        "重复唤起既不读取也不处理请求"
    );

    assert!(cpui::App::close_requested(&mut h.app, child));
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
    open_tool(&mut h, "验证请求");
    assert!(matches!(
        resource_commands(&mut commands[0]).as_slice(),
        [IcaCommand::GetSystemMsg]
    ));
    assert!(
        resource_commands(&mut commands[1]).is_empty(),
        "尚未收到回包的账号不能再次派发"
    );
    assert_eq!(
        h.app.chat.resources.requests.inbox(1).unwrap().list[0].state,
        State::Idle
    );
    h.ctx.set_windows(child, &[Window::MAIN, child]);
    inject(&mut h.app.chat, 1, "socketDisconnected", Value::Null);
    h.settle();
    h.click(Role::Button, "刷新验证消息");
    assert!(
        commands
            .iter_mut()
            .all(|rx| resource_commands(rx).is_empty())
    );
    inject(
        &mut h.app.chat,
        1,
        "onlineData",
        json!([{"uin":101,"online":true}]),
    );
    h.settle();
    h.click(Role::Button, "刷新验证消息");
    assert!(matches!(
        resource_commands(&mut commands[0]).as_slice(),
        [IcaCommand::GetSystemMsg]
    ));
    assert!(resource_commands(&mut commands[1]).is_empty());
}

#[test]
fn tools_opened_during_disconnect_resume_only_after_the_original_login_returns() {
    let (mut chat, mut commands) = fixture();
    chat.select(chat.rooms.iter().position(|r| r.account == 1).unwrap());
    inject(&mut chat, 1, "socketDisconnected", Value::Null);
    let mut h = Harness::with(
        Setup::new().size(1000, 680),
        App {
            chat,
            ..Default::default()
        },
    );
    let favorites = Tool::Favorites.window();
    let flash = Tool::Flash.window();
    open_tool(&mut h, "QQ 收藏");
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN, favorites]);
    h.settle();
    open_tool(&mut h, "QQ 闪传");
    let windows = &[Window::MAIN, favorites, flash];
    h.ctx.set_windows(flash, windows);
    h.settle();
    h.click(Role::TextInput, "闪传分享链接或文件集 ID");
    h.type_text("example-set");
    let other = h
        .app
        .chat
        .rooms
        .iter()
        .position(|r| r.account == 2)
        .unwrap();
    h.app.chat.select(other);
    inject(&mut h.app.chat, 1, "authSucceed", Value::Null);
    h.settle();
    assert!(h.get(Role::Button, "打开闪传").node.is_disabled());
    h.ctx.set_windows(favorites, windows);
    h.settle();
    assert!(
        commands
            .iter_mut()
            .all(|rx| resource_commands(rx).is_empty())
    );

    inject(
        &mut h.app.chat,
        1,
        "onlineData",
        json!([{"uin":101,"online":true}]),
    );
    h.settle();
    favorite_first_page(&mut commands[0])
        .send(Ok(json!({"collection_list":[]})))
        .unwrap();
    h.ctx.set_windows(flash, windows);
    h.settle();
    assert!(!h.get(Role::Button, "打开闪传").node.is_disabled());
    assert!(
        commands
            .iter_mut()
            .all(|rx| resource_commands(rx).is_empty())
    );

    // 断线时关窗也应丢掉等待意图；后续同号恢复不能重新激活。
    inject(&mut h.app.chat, 1, "socketDisconnected", Value::Null);
    assert!(cpui::App::close_requested(&mut h.app, favorites));
    assert!(cpui::App::close_requested(&mut h.app, flash));
    let resources = &mut h.app.chat.resources;
    assert!(!resources.favorites.resume(|_| Some(101)));
    assert!(!resources.browse.resume(|_| Some(101)));
}

#[test]
fn opening_readable_qq_tools_is_quiet_offline_or_before_identity_confirmation() {
    let (bridge, mut commands) = Bridge::simulated(1);
    let mut unconfirmed = Chat::new(Some(bridge));
    // 保留一个可见的会话，模拟重新校验身份期间仍能点开工具。
    unconfirmed.rooms[0] = crate::model::Room {
        id: 17,
        account: 1,
        remote_id: 17,
        name: "示例会话".into(),
        ..Default::default()
    };
    for chat in [Chat::new(None), unconfirmed] {
        let mut h = Harness::with(
            Setup::new().size(1000, 680),
            App {
                chat,
                ..Default::default()
            },
        );
        for entry in ["验证请求", "QQ 收藏"] {
            open_tool(&mut h, entry);
            h.settle();
            assert!(h.find(Role::Status, "离线演示不连接 Bridge").is_none());
            assert!(h.find(Role::Status, "没有可刷新的账号").is_none());
        }
        assert!(h.app.chat.resources.requests.inbox(1).is_none());
        assert!(!h.app.chat.resources.favorites.pending());
        assert!(h.app.chat.resources.favorites.error.is_none());
    }
    assert!(resource_commands(&mut commands[0]).is_empty());
}

#[test]
fn snapshot_keeps_newest_request_per_flag_and_failed_refresh_retains_loaded_rows() {
    let (mut chat, _commands) = fixture();
    inject(
        &mut chat,
        1,
        "setSystemMessages",
        json!([[
            {"flag": "older", "request_type": "friend", "user_id": 11, "nickname": "甲", "time": 100},
            {"flag": "newer", "request_type": "group", "sub_type": "invite", "user_id": 12, "nickname": "乙", "group_id": -7, "group_name": "示例群", "time": 300},
            {"flag": "older", "request_type": "friend", "user_id": 11, "nickname": "甲（改名）", "time": 200}
        ]]),
    );
    let inbox = chat.resources.requests.inbox(1).expect("账号 1 有列表");
    assert_eq!(
        inbox
            .list
            .iter()
            .map(|request| request.flag.as_str())
            .collect::<Vec<_>>(),
        ["newer", "older"]
    );
    assert_eq!(inbox.list[1].nickname, "甲（改名）");
    assert_eq!(inbox.list[0].kind, Kind::GroupInvite);

    // 对象形状以键兜底 flag；缺 flag 的数组项被丢弃。
    inject(
        &mut chat,
        2,
        "setSystemMessages",
        json!([{
            "key-only": {"request_type": "group", "user_id": 13, "nickname": "丙", "time": 5},
        }]),
    );
    let inbox = chat.resources.requests.inbox(2).expect("账号 2 有列表");
    assert_eq!(inbox.list.len(), 1);
    assert_eq!(inbox.list[0].flag, "key-only");
    assert_eq!(inbox.list[0].kind, Kind::GroupApply);

    // 同一业务规则的延续场景。
    {
        let (mut chat, _commands) = fixture();
        chat.resources.requests.begin(1);
        inject(
            &mut chat,
            1,
            "handleRequest",
            json!({"flag": "f1", "request_type": "friend", "user_id": 21, "nickname": "申请人", "time": 10}),
        );
        inject(
            &mut chat,
            1,
            "commandFailed",
            json!({"kind": "getSystemMsg"}),
        );
        let inbox = chat.resources.requests.inbox(1).expect("列表仍在");
        assert_eq!(inbox.list.len(), 1);
        assert!(!inbox.loading);
        assert!(inbox.error.is_some());
    }
}

#[test]
fn submission_targets_the_owning_account_and_failure_reopens_only_that_flag() {
    let (mut chat, mut commands) = fixture();
    for account in [1, 2] {
        inject(
            &mut chat,
            account,
            "handleRequest",
            json!({
                "flag": format!("f{account}"),
                "request_type": "friend",
                "user_id": 20 + account,
                "nickname": "申请人",
                "time": account as i64 * 10,
            }),
        );
    }

    assert!(submit(&mut chat, 1, "f1", true).is_ok());
    let Ok(IcaCommand::HandleRequest {
        request_type,
        flag,
        accept,
    }) = commands[0].try_recv()
    else {
        panic!("处理请求应提交到账号 1");
    };
    assert_eq!(
        (request_type.as_str(), flag.as_str(), accept),
        ("friend", "f1", true)
    );
    assert!(
        commands[1].try_recv().is_err(),
        "另一个账号不能收到这条处理请求"
    );

    // 已提交的请求不再重发，失败回执把它退回可重试。
    assert_eq!(
        submit(&mut chat, 1, "f1", true),
        Err("该请求已提交，请刷新列表确认")
    );
    assert!(commands[0].try_recv().is_err());
    inject(
        &mut chat,
        1,
        "commandFailed",
        json!({"kind": "handleRequest", "flag": "f1"}),
    );
    assert!(matches!(
        chat.resources.requests.inbox(1).expect("列表仍在").list[0].state,
        State::Failed(_)
    ));
    assert!(submit(&mut chat, 1, "f1", false).is_ok());
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::HandleRequest { accept: false, .. })
    ));
}

#[test]
fn deleted_favorites_are_hidden_and_a_repeated_page_stops_pagination() {
    let mut browser = Browser::default();
    let page = |result: Option<u32>| {
        serde_json::from_value::<browse::FavoritePage>(json!({
            "collection_list": [
                {"cid": "c1", "status": 1, "type": 1, "summary": {"text_summary": {"brief": "一"}}},
                {"cid": "c2", "status": 2, "type": 1},
                {"cid": "", "status": 1, "type": 1}
            ],
            "result": result,
        }))
        .expect("分页形状有效")
    };
    browser.apply_page(0, page(Some(215_000)));
    assert_eq!(browser.favorites.len(), 1);
    assert_eq!(browser.favorites[0].summary_text(), "一");
    assert!(browser.has_more);

    browser.apply_page(3, page(Some(215_000)));
    assert!(!browser.has_more, "重复页必须停止加载");
    assert_eq!(browser.favorites.len(), 1);
    assert!(browser.note.is_some());
}

#[test]
fn flash_input_undo_does_not_restore_a_different_accounts_share() {
    let (mut chat, _commands) = fixture();
    chat.resources.browse.rebind(Some(Owner {
        account: 1,
        uin: 101,
    }));
    let mut h = Harness::with(
        Setup::new().size(810, 660),
        App {
            chat,
            ..Default::default()
        },
    );
    let flash = Tool::Flash.window();
    h.ctx.set_windows(flash, &[Window::MAIN, flash]);
    h.settle();
    let input = "闪传分享链接或文件集 ID";
    h.click(Role::TextInput, input);
    h.type_text("first-fileset");
    h.shortcut(cpui::Shortcut::command('a'));
    h.key(Key::Backspace);
    assert!(h.app.chat.resources.browse.input.is_empty());
    h.shortcut(cpui::Shortcut::command('z'));
    assert_eq!(h.app.chat.resources.browse.input, "first-fileset");
    h.shortcut(cpui::Shortcut::command('a'));
    h.key(Key::Backspace);
    assert!(h.app.chat.resources.browse.input.is_empty());

    h.app.chat.resources.browse.rebind(Some(Owner {
        account: 2,
        uin: 102,
    }));
    h.settle();
    h.click(Role::TextInput, input);
    h.shortcut(cpui::Shortcut::command('z'));
    assert!(
        h.app.chat.resources.browse.input.is_empty(),
        "换绑后不能撤销回旧账号的分享"
    );
}

#[test]
fn chat_flash_share_uses_its_room_bridge_and_leaves_other_links_external() {
    let (mut chat, mut commands) = fixture();
    let official = "https://qfile.qq.com/q/OfflineFixture01?from=chat";
    let external = "https://qfile.qq.com.invalid/q/OfflineFixture01";
    let origin = chat
        .rooms
        .iter()
        .position(|room| room.account == 2)
        .unwrap();
    let other = chat
        .rooms
        .iter()
        .position(|room| room.account == 1)
        .unwrap();
    chat.select(origin);
    for room in &mut chat.rooms {
        room.loading = false;
    }
    chat.rooms[origin].messages = vec![crate::model::Message {
        id: 41,
        author: "测试用户".into(),
        text: format!(
            "闪传：{official}

普通链接：{external}"
        ),
        ..Default::default()
    }];
    let mut h = Harness::with(
        Setup::new().size(900, 700),
        App {
            chat,
            ..Default::default()
        },
    );
    h.click(Role::Button, "当前会话操作");
    let detached = h.click(Role::MenuItem, "在独立窗口打开").open_windows[0].0;
    h.app.chat.select(other);
    h.ctx.set_windows(detached, &[Window::MAIN, detached]);
    h.settle();
    for rx in &mut commands {
        while rx.try_recv().is_ok() {}
    }

    let browser = h.click(Role::Link, external);
    assert!(browser.open_windows.is_empty());
    h.get(Role::Dialog, "打开外部链接？");
    h.click(Role::Button, "取消");

    let opened = h.click(Role::Link, official);
    assert_eq!(opened.open_windows[0].0, Tool::Flash.window());
    assert!(h.find(Role::Dialog, "打开外部链接？").is_none());
    assert!(
        !std::iter::from_fn(|| commands[0].try_recv().ok())
            .any(|cmd| matches!(cmd, IcaCommand::QueryResource { .. }))
    );
    let Some((event, request, reply)) = std::iter::from_fn(|| commands[1].try_recv().ok())
        .find_map(|cmd| match cmd {
            IcaCommand::QueryResource {
                event,
                request,
                result_tx,
            } => Some((event, request, result_tx)),
            _ => None,
        })
    else {
        panic!("闪传分享应由消息所在的 Bridge 解析");
    };
    assert_eq!(event, "flashTransferRequest");
    assert_eq!(
        request,
        json!({"action":"resolve", "input":"https://qfile.qq.com/q/OfflineFixture01"})
    );
    reply.send(Ok(json!("synthetic-fileset"))).unwrap();

    let flash = Tool::Flash.window();
    h.ctx.set_windows(flash, &[Window::MAIN, detached, flash]);
    h.settle();
    let Ok(IcaCommand::QueryResource {
        request, result_tx, ..
    }) = commands[1].try_recv()
    else {
        panic!("解析后应自动读取根目录");
    };
    assert_eq!(
        request,
        json!({"action":"list", "fileset_id":"synthetic-fileset", "parent_id":""})
    );
    result_tx
        .send(Ok(
            json!([{"name":"示例文件夹", "is_dir":true, "cli_fileid":"folder-1"}]),
        ))
        .unwrap();
    h.settle();
    assert_eq!(h.app.chat.resources.browse.files[0].name, "示例文件夹");

    inject(&mut h.app.chat, 2, "socketDisconnected", Value::Null);
    h.settle();
    assert!(h.app.chat.resources.browse.files.is_empty());
    assert!(h.app.chat.resources.browse.input.is_empty());
    inject(
        &mut h.app.chat,
        2,
        "onlineData",
        json!([{"uin":102,"online":true}]),
    );
    h.settle();
    assert!(
        commands
            .iter_mut()
            .all(|rx| resource_commands(rx).is_empty()),
        "重连不可重放聊天分享"
    );
    h.click(Role::TextInput, "闪传分享链接或文件集 ID");
    h.type_text("new-fileset");
    h.click(Role::Button, "打开闪传");
    assert!(matches!(
        resource_commands(&mut commands[1]).as_slice(),
        [IcaCommand::QueryResource { event: "flashTransferRequest", request, .. }]
            if request == &json!({"action":"resolve", "input":"new-fileset"})
    ));
    assert!(resource_commands(&mut commands[0]).is_empty());
}

#[test]
fn panel_asks_before_submitting_the_request() {
    let (mut chat, mut commands) = fixture();
    inject(
        &mut chat,
        1,
        "handleRequest",
        json!({"flag": "f1", "request_type": "friend", "user_id": 21, "nickname": "申请人", "time": 10}),
    );
    // 夹具不回应历史请求：清掉加载态，时间线才不会一直转圈。
    chat.rooms[chat.selected].loading = false;
    let mut h = Harness::with(
        Setup::new().size(900, 700),
        App {
            chat,
            ..Default::default()
        },
    );
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::FetchGroupInfo { .. })
    ));
    let child = Tool::Requests.window();
    h.ctx.set_windows(child, &[Window::MAIN, child]);
    h.settle();
    assert!(
        h.find(Role::Button, "同意").is_some(),
        "菜单打开后应列出请求"
    );

    // 点“同意”只进入确认步骤，命令还没下发。
    h.click(Role::Button, "同意");
    h.settle();
    assert!(commands[0].try_recv().is_err());
    assert!(h.find(Role::Button, "确认同意").is_some());

    h.click(Role::Button, "确认同意");
    h.settle();
    assert!(matches!(
        commands[0].try_recv(),
        Ok(IcaCommand::HandleRequest { accept: true, .. })
    ));

    // 提交后同一条请求不再出现操作按钮，避免重复处理。
    assert!(h.find(Role::Button, "同意").is_none());
}
#[test]
fn favorite_search_and_type_filter_only_narrow_loaded_items() {
    let mut browser = Browser::default();
    browser.apply_page(
        0,
        browse::FavoritePage {
            collection_list: vec![
                browse::Favorite {
                    cid: "c1".into(),
                    status: Some(1),
                    kind: Some(1),
                    summary: json!({"text_summary": {"brief": "旅行计划"}}),
                    author: Some(browse::Author {
                        num_id: Some(json!(1001)),
                        str_id: None,
                        group_name: None,
                    }),
                    ..Default::default()
                },
                browse::Favorite {
                    cid: "c2".into(),
                    status: Some(1),
                    kind: Some(3),
                    summary: json!({"gallery_summary": {"notes": "海边日落"}}),
                    author: Some(browse::Author {
                        num_id: None,
                        str_id: Some("摄影群".into()),
                        group_name: None,
                    }),
                    ..Default::default()
                },
                browse::Favorite {
                    cid: "c3".into(),
                    status: Some(1),
                    kind: Some(6),
                    summary: json!({"file_summary": {"file_info": {"name": "报表.xlsx"}}}),
                    ..Default::default()
                },
            ],
            total_count: Some(3),
            result: None,
        },
    );
    let pages = (browser.next_offset, browser.has_more);

    assert_eq!(browser.visible_count(), 3);
    browser.query = "旅行".into();
    assert_eq!(browser.visible_count(), 1, "摘要命中");
    browser.query = "摄影群".into();
    assert_eq!(browser.visible_count(), 1, "发送者命中");
    browser.query = "1001".into();
    assert_eq!(browser.visible_count(), 1, "数字 QQ 命中");

    browser.query.clear();
    browser.filter = browse::FavoriteFilter::File;
    assert_eq!(browser.visible_count(), 1);
    assert!(browser.visible().all(|item| item.cid == "c3"));

    // 没有命中：靠 filtering() 与空集合区分「没加载」和「筛没了」。
    browser.filter = browse::FavoriteFilter::Audio;
    assert_eq!(browser.visible_count(), 0);
    assert!(browser.filtering());
    // 筛选不碰分页游标。
    assert_eq!((browser.next_offset, browser.has_more), pages);
}

#[test]
fn flash_flow_trims_resolve_id_and_keeps_missing_urls_for_failure_details() {
    let owner = Owner {
        account: 1,
        uin: 100,
    };
    let mut browser = Browser::default();
    browser.rebind(Some(owner));
    let ask = |browser: &mut Browser| {
        let (tx, rx) = oneshot::channel();
        browser.begin(
            owner,
            Query::FlashUrls {
                id: "fs".into(),
                files: Vec::new(),
                prefix: String::new(),
            },
            rx,
        );
        tx
    };

    let reply = ask(&mut browser);
    reply
        .send(Ok(json!([
            {"path": "dir/a.txt", "url": "https://example.test/a", "size": 12},
            {"path": "dir/b.jpg", "url": "", "size": "34"},
            {"path": "c.bin", "url": "https://example.test/c", "size": 0}
        ])))
        .expect("回包通道存活");
    assert!(browser.poll().is_none());
    assert!(browser.error.is_none());
    let downloads = browser.take_downloads();
    assert_eq!(downloads.len(), 3, "缺少地址的文件也要能显示失败明细");
    assert_eq!(downloads[0].file_name(), "a.txt");
    assert_eq!(downloads[2].file_name(), "c.bin");
    assert_eq!(downloads[2].bytes(), Some(0));
    assert!(
        browser
            .note
            .as_deref()
            .is_some_and(|note| note.contains("1 个缺少地址")),
        "缺少地址的数量要写进状态文案"
    );
    assert!(browser.take_downloads().is_empty(), "取走后不重复入队");

    // 整批都没有地址：给出可读错误，而不是静默成功。
    let reply = ask(&mut browser);
    reply
        .send(Ok(json!([{"path": "x", "url": "  "}])))
        .expect("回包通道存活");
    assert!(browser.poll().is_none());
    assert!(
        browser
            .error
            .as_deref()
            .is_some_and(|error| error.contains("没有可用下载地址"))
    );
    assert_eq!(browser.take_downloads()[0].file_name(), "x");

    // 同一业务规则的延续场景。
    {
        let owner = Owner {
            account: 1,
            uin: 100,
        };
        let mut browser = Browser::default();
        browser.rebind(Some(owner));

        let (tx, rx) = oneshot::channel();
        browser.begin(owner, Query::Resolve("abc".into()), rx);
        tx.send(Ok(Value::String("  abc  ".into())))
            .expect("回包通道存活");
        let Some(Query::Directory { id, folders }) = browser.poll() else {
            panic!("应继续列根目录");
        };
        assert_eq!(id, "abc");
        assert!(folders.is_empty());

        let (tx, rx) = oneshot::channel();
        browser.begin(owner, Query::Resolve("  ".into()), rx);
        tx.send(Ok(Value::String("   ".into())))
            .expect("回包通道存活");
        assert!(browser.poll().is_none());
        assert!(browser.error.is_some());
        assert_eq!(
            browser.fileset.as_deref(),
            Some("abc"),
            "无效 ID 不能顶掉已打开的目录"
        );
    }
}
#[test]
fn flash_download_targets_stay_bound_to_their_account_across_enqueue_and_reset() {
    let owner = Owner {
        account: 1,
        uin: 101,
    };
    let mut resources = Resources::default();
    resources.browse.rebind(Some(owner));
    resources.browse.target = Some(FlashTarget {
        owner,
        folder: PathBuf::from("C:/tmp/flash"),
    });
    resources.pending_flash = Some(FlashPending {
        owner,
        key: 1,
        id: "old-fileset".into(),
        files: vec![json!({"name": "a.txt", "cli_fileid": "f1", "is_dir": false})],
        prefix: String::new(),
    });

    // 别的账号断开不影响这次下载。
    resources.reset(2, true);
    assert!(resources.pending_flash.is_some());

    resources.reset(1, true);
    assert!(
        resources.pending_flash.is_none(),
        "旧文件集的 pending 必须作废，不能带着旧 ID 继续等回包"
    );
    assert!(resources.browse.owner().is_none());
    assert!(
        resources.browse.target.is_none(),
        "旧账号选好的目录不能留给新账号"
    );
    assert!(resources.browse.take_downloads().is_empty());
    assert!(
        resources
            .browse
            .note
            .as_deref()
            .is_some_and(|note| note.contains("已取消")),
        "作废要有可读提示，不能静默丢弃"
    );

    // 同一业务规则的延续场景。
    {
        let (mut chat, _commands) = fixture();
        let first = chat
            .rooms
            .iter()
            .position(|room| room.account == 1)
            .expect("账号 1 有会话");
        let second = chat
            .rooms
            .iter()
            .position(|room| room.account == 2)
            .expect("账号 2 有会话");
        let target = FlashTarget {
            owner: Owner {
                account: 1,
                uin: 101,
            },
            folder: PathBuf::from("C:/tmp/flash"),
        };

        chat.select(first);
        chat.resources.browse.rebind(Some(target.owner));
        assert!(flash_guard(&chat, &target).is_ok());

        // 主窗切账号不影响独立闪传；只有闪传窗口本身改绑时才取消旧目标。
        chat.select(second);
        assert!(flash_guard(&chat, &target).is_ok());
        let owner = current_owner(&chat);
        chat.resources.browse.rebind(owner);
        assert_eq!(
            flash_guard(&chat, &target),
            Err("账号已变更，闪传下载已取消")
        );
    }
}

#[test]
fn flash_batch_progress_remains_scrollable_and_outlives_its_window() {
    let (mut chat, _commands) = fixture();
    let owner = Owner {
        account: 1,
        uin: 101,
    };
    let browser = &mut chat.resources.browse;
    browser.rebind(Some(owner));
    browser.target = Some(FlashTarget {
        owner,
        folder: PathBuf::from("synthetic-flash-folder"),
    });
    let (reply, rx) = oneshot::channel();
    browser.begin(
        owner,
        Query::FlashUrls {
            id: "synthetic-fileset".into(),
            files: vec![],
            prefix: String::new(),
        },
        rx,
    );
    let rows: Vec<_> = (1..=15)
        .map(|index| {
            json!({
                "path": format!("样本-{index:02}.bin"),
                "url": if index == 15 { "" } else { "https://files.qq.com/fixture" },
                "size": 8192,
            })
        })
        .collect();
    reply.send(Ok(json!(rows))).unwrap();

    let flash = Tool::Flash.window();
    let mut h = Harness::with(
        Setup::new().size(640, 480),
        App {
            chat,
            ..Default::default()
        },
    );
    h.ctx.set_windows(flash, &[Window::MAIN, flash]);
    h.frame();
    cpui::doctest::update(|app| h.app.chat.transfers.update(app));
    h.frame();
    h.get(Role::Dialog, "闪传下载进度");
    h.get(Role::Label, "总计已处理 1/15 项 · 完成 0 · 失败 1");
    assert!(
        h.all(Role::Status)
            .iter()
            .all(|node| node.name().is_none_or(|name| !name.contains("下载")))
    );
    assert_eq!(
        h.app
            .chat
            .transfers
            .jobs
            .iter()
            .filter(|job| job.status == transfers::JobStatus::Downloading)
            .count(),
        4
    );
    assert!(
        h.all(Role::Label)
            .iter()
            .any(|node| node.name() == Some("等待下载"))
    );

    let job = &mut h.app.chat.transfers.jobs[0];
    let (complete, result) = mpsc::channel();
    job.progress.store(3072, Ordering::Relaxed);
    job.rx = Some(result);
    h.frame();
    let first = h.get(Role::Label, "下载中 3 / 8 KiB").center();
    let dialog = h.get(Role::Dialog, "闪传下载进度").rect();
    assert!(
        h.find(Role::Label, "样本-15.bin")
            .is_none_or(|row| row.center().1 >= dialog.y + dialog.h)
    );
    h.scroll_at(first, 0.0, 2_000.0);
    let last_y = h.get(Role::Label, "样本-15.bin").center().1;
    assert!(last_y > dialog.y && last_y < dialog.y + dialog.h);
    h.get(Role::Label, "失败：没有可用下载地址");
    h.get(Role::Label, "总计已处理 1/15 项 · 完成 0 · 失败 1");

    assert!(!h.key(Key::Escape).request_close, "Esc 只关闭进度层");
    assert!(h.find(Role::Dialog, "闪传下载进度").is_none());
    assert!(cpui::App::close_requested(&mut h.app, flash));
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    complete.send(Ok("样本-01.bin".into())).unwrap();
    cpui::doctest::update(|app| h.app.chat.transfers.update(app));
    assert_eq!(
        h.app.chat.transfers.jobs[4].status,
        transfers::JobStatus::Downloading,
        "下载槽空出后即使闪传已关闭也应按顺序启动下一项"
    );

    h.ctx.set_windows(flash, &[Window::MAIN, flash]);
    h.app.chat.resources.browse.rebind(Some(Owner {
        account: 2,
        uin: 102,
    }));
    h.frame();
    h.click(Role::Button, "下载进度");
    h.get(Role::Label, "当前账号暂无闪传下载任务");
    h.key(Key::Escape);
    h.app.chat.resources.browse.rebind(Some(owner));
    h.frame();
    h.click(Role::Button, "下载进度");
    h.get(Role::Label, "总计已处理 2/15 项 · 完成 1 · 失败 1");
}

fn favorite_page(items: &[(&str, u32, &str)]) -> browse::FavoritePage {
    browse::FavoritePage {
        collection_list: items
            .iter()
            .map(|(cid, kind, brief)| browse::Favorite {
                cid: (*cid).into(),
                status: Some(1),
                kind: Some(*kind),
                summary: json!({"text_summary": {"brief": brief}}),
                ..Default::default()
            })
            .collect(),
        total_count: Some(items.len()),
        result: None,
    }
}

fn favorite_detail(cid: &str, text: &str) -> browse::Detail {
    serde_json::from_value(json!({
        "collection": {"cid": cid, "status": 1, "type": 1},
        "content": {"text_content": {"data": text}}
    }))
    .expect("详情形状有效")
}

#[test]
fn favorite_draft_validates_and_builds_add_payloads() {
    let mut text = browse::FavoriteDraft {
        kind: browse::DraftKind::Text,
        text: "   ".into(),
        title: "文本收藏不带标题".into(),
        ..Default::default()
    };
    assert_eq!(text.request(), Err("请输入正文"));
    text.text = "旅行清单".into();
    assert_eq!(
        text.request().expect("文本收藏可提交"),
        json!({"action": "add", "favorite": {"type": "text", "text": "旅行清单", "custom_group_id": 0}})
    );

    // 链接只接受 http/https 且不带内嵌账号密码，与 Electron 的 safeFavoriteUrl 同口径。
    let mut link = browse::FavoriteDraft {
        kind: browse::DraftKind::Link,
        ..Default::default()
    };
    for bad in [
        "",
        "example.com/post",
        "ftp://example.com/post",
        "javascript:alert(1)",
        "https://user:secret@example.com/post",
    ] {
        link.url = bad.into();
        assert_eq!(
            link.request(),
            Err("请输入有效的 HTTP 或 HTTPS 链接"),
            "{bad}"
        );
    }
    link.url = "  https://example.com/post  ".into();
    link.title = " 一篇文章 ".into();
    link.brief = " 摘要 ".into();
    assert_eq!(
        link.request().expect("链接收藏可提交"),
        json!({"action": "add", "favorite": {
            "type": "link", "url": "https://example.com/post",
            "title": "一篇文章", "brief": "摘要", "custom_group_id": 0
        }})
    );
    link.title = "长".repeat(browse::TITLE_MAX + 1);
    assert_eq!(link.request(), Err("标题过长，请控制在 200 字以内"));

    // HTML 笔记：空正文拒绝，提交 html/title/brief。
    let mut rich = browse::FavoriteDraft {
        kind: browse::DraftKind::Rich,
        title: "  笔记  ".into(),
        html: "  \n\t ".into(),
        ..Default::default()
    };
    assert_eq!(rich.request(), Err("请输入 HTML 正文"));
    rich.html = "<p>笔记</p>".into();
    rich.brief = "b".into();
    assert_eq!(
        rich.request().expect("HTML 笔记可提交"),
        json!({"action": "add", "favorite": {
            "type": "rich", "html": "<p>笔记</p>",
            "title": "笔记", "brief": "b", "custom_group_id": 0
        }})
    );
}

#[test]
fn favorite_delete_rolls_back_on_failed_receipt_and_refreshes_on_success() {
    let owner = Owner {
        account: 1,
        uin: 101,
    };
    let mut browser = Browser::default();
    browser.rebind(Some(owner));
    browser.apply_page(
        0,
        favorite_page(&[("c1", 1, "一"), ("c2", 1, "二"), ("c3", 1, "三")]),
    );
    browser.selected = Some("c2".into());
    browser.detail = Some(favorite_detail("c2", "二"));
    let ids = |browser: &Browser| -> Vec<String> {
        browser
            .favorites
            .iter()
            .map(|item| item.cid.clone())
            .collect()
    };

    // 失败回执：乐观摘除的内容按原位置放回，选中与详情一并恢复。
    let (tx, rx) = oneshot::channel();
    browser.begin_delete(owner, "c2", rx).expect("可发起删除");
    assert_eq!(ids(&browser), ["c1", "c3"], "确认后先乐观移除");
    assert!(browser.selected.is_none() && browser.detail.is_none());
    assert!(browser.mutating());
    tx.send(Err("当前协议库不支持收藏管理".into()))
        .expect("回执通道存活");
    assert!(browser.poll().is_none());
    assert!(!browser.mutating());
    assert_eq!(ids(&browser), ["c1", "c2", "c3"], "失败必须回滚到原位置");
    assert_eq!(browser.selected.as_deref(), Some("c2"));
    assert_eq!(browser.detail.as_ref().and_then(|d| d.text()), Some("二"));
    assert!(
        browser
            .error
            .as_deref()
            .is_some_and(|error| error.contains("不支持收藏管理"))
    );

    // 结果码非 0 也算失败。
    let (tx, rx) = oneshot::channel();
    browser.error = None;
    browser.begin_delete(owner, "c2", rx).expect("可重试删除");
    tx.send(Ok(json!({"results": [{"id": "c2", "result": -10001}]})))
        .expect("回执通道存活");
    assert!(browser.poll().is_none());
    assert_eq!(ids(&browser), ["c1", "c2", "c3"]);
    assert!(
        browser
            .error
            .as_deref()
            .is_some_and(|error| error.contains("-10001"))
    );

    // 成功：保持已删状态并发出首页刷新，重新对齐游标。
    let (tx, rx) = oneshot::channel();
    browser.error = None;
    browser.begin_delete(owner, "c2", rx).expect("可再次删除");
    tx.send(Ok(json!({"results": [{"id": "c2", "result": 0}]})))
        .expect("回执通道存活");
    assert!(matches!(browser.poll(), Some(Query::Favorites(0))));
    assert_eq!(ids(&browser), ["c1", "c3"]);
    assert!(browser.error.is_none());

    // 读查询在途时不允许再开写操作，避免旧游标与乐观摘除互相覆盖。
    let (_read_tx, read_rx) = oneshot::channel();
    browser.begin(owner, Query::Favorites(0), read_rx);
    assert_eq!(
        browser.begin_delete(owner, "c1", oneshot::channel().1),
        Err("正在处理上一个请求，请稍候")
    );
}

#[test]
fn favorite_add_lifecycle_keeps_draft_and_selects_created_item() {
    let (mut chat, mut commands) = fixture();
    let account = chat.rooms[chat.selected].account;
    let owner = Owner {
        account,
        uin: chat.account_uid(account).expect("夹具账号已确认"),
    };
    let channel = &mut commands[account - 1];
    chat.resources.favorites.rebind(Some(owner));
    chat.resources.favorites.composing = true;
    chat.resources.favorites.draft.text = "新收藏正文".into();

    assert!(submit_favorite_add(&mut chat));
    let Ok(IcaCommand::QueryResource {
        event,
        request,
        result_tx,
    }) = channel.try_recv()
    else {
        panic!("应发出 favoritesRequest");
    };
    assert_eq!(event, "favoritesRequest");
    assert_eq!(
        request,
        json!({"action": "add", "favorite": {"type": "text", "text": "新收藏正文", "custom_group_id": 0}})
    );
    assert!(chat.resources.favorites.mutating());

    // 失败回执：草稿保留、表单留在原地，错误就地显示。
    result_tx
        .send(Err("当前协议库不支持收藏管理".into()))
        .expect("回执通道存活");
    assert!(chat.resources.favorites.poll().is_none());
    assert!(!chat.resources.favorites.mutating());
    assert!(chat.resources.favorites.composing);
    assert_eq!(chat.resources.favorites.draft.text, "新收藏正文");
    assert!(
        chat.resources
            .favorites
            .form_error
            .as_deref()
            .is_some_and(|error| error.contains("不支持收藏管理"))
    );

    // 成功回执：关闭表单并刷新首页；新条目出现在首页后自动选中并读详情。
    assert!(submit_favorite_add(&mut chat));
    let Ok(IcaCommand::QueryResource { result_tx, .. }) = channel.try_recv() else {
        panic!("重试应再次发出 favoritesRequest");
    };
    result_tx
        .send(Ok(json!({"cid": "new-1"})))
        .expect("回执通道存活");
    assert!(matches!(
        chat.resources.favorites.poll(),
        Some(Query::Favorites(0))
    ));
    assert!(!chat.resources.favorites.composing);
    assert!(chat.resources.favorites.draft.text.is_empty());
    let (page_tx, page_rx) = oneshot::channel();
    chat.resources
        .favorites
        .begin(owner, Query::Favorites(0), page_rx);
    page_tx
        .send(Ok(json!({"collection_list": [
            {"cid": "new-1", "status": 1, "type": 1, "summary": {"text_summary": {"brief": "新收藏正文"}}},
            {"cid": "old-1", "status": 1, "type": 1, "summary": {"text_summary": {"brief": "旧收藏"}}}
        ], "total_count": 2})))
        .expect("回包通道存活");
    assert!(matches!(
        chat.resources.favorites.poll(),
        Some(Query::Detail(cid)) if cid == "new-1"
    ));
    assert_eq!(chat.resources.favorites.note.as_deref(), Some("已创建收藏"));

    // 离线演示不允许创建，给出状态提示而不是静默。
    let mut offline = Chat::new(None);
    offline.resources.favorites.composing = true;
    offline.resources.favorites.draft.text = "离线".into();
    assert!(!submit_favorite_add(&mut offline));
    assert!(!offline.resources.favorites.mutating());
    assert!(
        offline
            .resources
            .favorites
            .form_error
            .as_deref()
            .is_some_and(|error| error.contains("离线"))
    );

    // 同一业务规则的延续场景。
    {
        let owner = Owner {
            account: 1,
            uin: 101,
        };
        let mut browser = Browser::default();
        browser.rebind(Some(owner));
        browser.open_composer();
        browser.draft.text = "第一版".into();
        let (tx, rx) = oneshot::channel();
        browser.begin_add(owner, rx).expect("可发起新增");

        // 提交后用户又改了文字：迟到的成功回执不能清掉新内容。
        browser.draft.text = "第二版".into();
        tx.send(Ok(json!({"cid": "new-1"}))).expect("回执通道存活");
        assert!(matches!(browser.poll(), Some(Query::Favorites(0))));
        assert!(browser.composing, "草稿已变，表单保持打开");
        assert_eq!(browser.draft.text, "第二版");
        assert!(browser.form_error.is_none());

        // 取消后重开并写了新草稿：同样不被在途回执覆盖。
        browser.discard_draft();
        browser.open_composer();
        browser.draft.text = "提交中的一份".into();
        let (tx, rx) = oneshot::channel();
        browser.begin_add(owner, rx).expect("可再次发起新增");
        browser.discard_draft();
        browser.open_composer();
        browser.draft.text = "重新写的".into();
        tx.send(Ok(json!({"cid": "new-2"}))).expect("回执通道存活");
        assert!(matches!(browser.poll(), Some(Query::Favorites(0))));
        assert!(browser.composing);
        assert_eq!(browser.draft.text, "重新写的");

        // 草稿仍是提交时的快照，成功后才收起表单并清空。
        let (tx, rx) = oneshot::channel();
        browser.begin_add(owner, rx).expect("可再次发起新增");
        tx.send(Ok(json!({"cid": "new-3"}))).expect("回执通道存活");
        assert!(matches!(browser.poll(), Some(Query::Favorites(0))));
        assert!(!browser.composing);
        assert!(browser.draft.text.is_empty());
    }

    // 同一业务规则的延续场景。
    {
        let owner = Owner {
            account: 1,
            uin: 101,
        };
        let mut browser = Browser::default();
        browser.rebind(Some(owner));
        browser.open_composer();
        browser.draft.text = "提交中的草稿".into();
        let (tx, rx) = oneshot::channel();
        browser.begin_add(owner, rx).expect("可发起新增");
        // 表单被收起（例如窗口关闭或草稿被放弃）：失败原因仍要能在列表上方看到。
        browser.discard_draft();
        tx.send(Err("当前协议库不支持收藏管理".into()))
            .expect("回执通道存活");
        assert!(browser.poll().is_none());
        assert!(!browser.composing);
        assert!(
            browser.form_error.is_none(),
            "表单已收起，不能把原因写进看不见的表单"
        );
        assert!(
            browser
                .error
                .as_deref()
                .is_some_and(|error| error.contains("不支持收藏管理"))
        );

        // 表单还开着但用户已经改了草稿：原因同样可见，且不动用户的新内容。
        browser.open_composer();
        browser.error = None;
        browser.draft.text = "第一版".into();
        let (tx, rx) = oneshot::channel();
        browser.begin_add(owner, rx).expect("可再次发起新增");
        browser.draft.text = "第二版".into();
        tx.send(Err("ACK 等待超时".into())).expect("回执通道存活");
        assert!(browser.poll().is_none());
        assert!(browser.composing);
        assert_eq!(browser.draft.text, "第二版");
        assert!(browser.form_error.is_none());
        assert!(
            browser
                .error
                .as_deref()
                .is_some_and(|error| error.contains("ACK 等待超时"))
        );
    }
}

#[test]
fn favorite_mutation_state_is_dropped_when_the_account_changes() {
    let first = Owner {
        account: 1,
        uin: 101,
    };
    let second = Owner {
        account: 2,
        uin: 102,
    };
    let mut browser = Browser::default();
    browser.rebind(Some(first));
    browser.apply_page(0, favorite_page(&[("c1", 1, "一")]));
    browser.selected = Some("c1".into());
    let (tx, rx) = oneshot::channel();
    browser.begin_delete(first, "c1", rx).expect("可发起删除");
    assert!(browser.favorites.is_empty());

    // 切到另一个账号：旧账号的乐观删除与回执槽一起丢弃，新账号从干净状态开始。
    browser.rebind(Some(second));
    assert!(browser.favorites.is_empty());
    assert!(browser.selected.is_none() && browser.detail.is_none());
    assert!(!browser.mutating());
    assert!(browser.error.is_none() && browser.note.is_none());
    assert!(browser.poll().is_none());
    // 旧回执到达时接收端已经不在，不能污染新账号的列表。
    assert!(
        tx.send(Ok(json!({"results": [{"id": "c1", "result": 0}]})))
            .is_err()
    );
    assert!(browser.poll().is_none());
    assert!(browser.favorites.is_empty());
    assert!(browser.note.is_none());
}
#[test]
fn favorite_delete_without_receipt_data_restores_and_reconciles_by_refresh() {
    let owner = Owner {
        account: 1,
        uin: 101,
    };
    let mut browser = Browser::default();
    browser.rebind(Some(owner));

    // 网关回 ok 却给不出可核对的结果：不能当作已删除，先恢复列表再刷新首页核对。
    for receipt in [
        Value::Null,
        json!({"success": true}),
        json!({"results": []}),
    ] {
        browser.apply_page(0, favorite_page(&[("c1", 1, "一"), ("c2", 1, "二")]));
        browser.selected = Some("c2".into());
        browser.detail = Some(favorite_detail("c2", "二"));
        let (tx, rx) = oneshot::channel();
        browser.error = None;
        browser.begin_delete(owner, "c2", rx).expect("可发起删除");
        tx.send(Ok(receipt.clone())).expect("回执通道存活");
        let next = browser.poll();
        assert!(
            matches!(next, Some(Query::Favorites(0))),
            "未确认时要刷新核对：{receipt}"
        );
        assert_eq!(
            browser.favorites.len(),
            2,
            "未确认时先恢复，不误删：{receipt}"
        );
        assert_eq!(browser.selected.as_deref(), Some("c2"));
        assert!(browser.error.is_none());

        // 首页回包以服务端为准：服务端确实删掉了，列表随之收敛。
        let (page_tx, page_rx) = oneshot::channel();
        browser.begin(owner, Query::Favorites(0), page_rx);
        page_tx
            .send(Ok(json!({
                "collection_list": [{"cid": "c1", "status": 1, "type": 1}],
                "total_count": 1
            })))
            .expect("回包通道存活");
        assert!(browser.poll().is_none());
        assert_eq!(
            browser
                .favorites
                .iter()
                .map(|item| item.cid.as_str())
                .collect::<Vec<_>>(),
            ["c1"],
            "刷新后以服务端为准：{receipt}"
        );
        assert!(
            browser
                .note
                .as_deref()
                .is_some_and(|note| note.contains("核对"))
        );
    }
}
