//! 只通过内存命令通道与合成事件验证列表、提交与分页规则。

use super::*;
use crate::App;
use crate::bridge::Bridge;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::resources::browse::FlashTarget;
use crate::resources::requests::{Kind, State};
use cpui_test::{Harness, Role, Setup};
use serde_json::{Value, json};
use std::path::PathBuf;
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

#[test]
fn snapshot_keeps_one_row_per_flag_newest_first_and_accepts_object_shape() {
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
fn failed_refresh_keeps_loaded_requests_and_reports_the_error() {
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
fn flash_resolve_trims_the_id_and_rejects_blank_input() {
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
    open(&mut chat);
    let mut h = Harness::with(
        Setup::new().size(900, 700),
        App {
            chat,
            ..Default::default()
        },
    );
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
fn flash_urls_queue_what_has_addresses_and_report_the_rest() {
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
    assert_eq!(downloads.len(), 2, "只有带地址的条目入队");
    assert_eq!(downloads[0].file_name(), "a.txt");
    assert_eq!(downloads[1].file_name(), "c.bin");
    assert_eq!(downloads[1].bytes(), Some(0));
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
    assert!(browser.take_downloads().is_empty());
}
#[test]
fn flash_pending_is_cancelled_by_its_own_account_reset() {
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
}

#[test]
fn flash_enqueue_refuses_a_target_from_another_account() {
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
    assert!(flash_guard(&chat, &target).is_ok());

    // 切到另一个账号后，同一个目标必须被拒绝，不能把旧文件集塞进新账号。
    chat.select(second);
    assert_eq!(
        flash_guard(&chat, &target),
        Err("账号已变更，闪传下载已取消")
    );
}
