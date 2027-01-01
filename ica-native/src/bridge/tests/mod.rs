//! 仅用内存命令通道模拟传输；不读取本机配置，不创建任何 Socket.IO 连接。

use super::*;
use crate::model::{Chat, Message, Picture};
use crate::preferences::Reading;
use serde_json::{Value, json};
use std::sync::mpsc as signal;

struct Fixture {
    chat: Chat,
    wake: signal::Receiver<()>,
    first: mpsc::UnboundedReceiver<IcaCommand>,
    second: mpsc::UnboundedReceiver<IcaCommand>,
}

impl Fixture {
    fn new() -> Self {
        let mut fixture = Self::deferred();
        for account in [1, 2] {
            fixture.connect_with(account, sample_rooms());
        }
        fixture
    }

    fn deferred() -> Self {
        let (tx, wake) = signal::channel();
        let mut bridge = Bridge::new(Arc::new(move || {
            let _ = tx.send(());
        }))
        .unwrap();
        // 两个同名连接、一个已禁用连接。配置名称和地址都不能作为跨账号路由依据。
        let row = |host: &str| {
            format!(
                "[[bridges]]\nname = '同名'\nurl = 'wss://{host}.invalid'\nprivate_key = '{}'\n",
                "00".repeat(32)
            )
        };
        let configs = config::parse(&format!(
            "{}enable = false\n{}{}",
            row("disabled"),
            row("first"),
            row("second")
        ))
        .unwrap();
        let [first_config, second_config] = configs.bridges.as_slice() else {
            panic!("只应启用两个连接")
        };
        assert!(first_config.url.contains("first") && second_config.url.contains("second"));
        let (_, first) = bridge.register(first_config.name.parse().unwrap(), None);
        let (_, second) = bridge.register(second_config.name.parse().unwrap(), None);
        bridge
            .sessions
            .get_mut(&1)
            .unwrap()
            .label
            .clone_from(&first_config.label);
        bridge
            .sessions
            .get_mut(&2)
            .unwrap()
            .label
            .clone_from(&second_config.label);
        Self {
            chat: Chat::new(Some(bridge)),
            wake,
            first,
            second,
        }
    }

    fn connect_with(&mut self, account: usize, rooms: Value) {
        self.emit(
            account,
            "onlineData",
            json!([{"uin":account,"online":true}]),
        );
        self.emit(account, "setAllRooms", json!([rooms]));
    }

    fn emit(&mut self, account: usize, name: &str, data: Value) -> bool {
        let chat = &mut self.chat;
        let bridge = chat.bridge.as_mut().unwrap();
        bridge
            .events
            .send(BridgeEvent::from_protocol(account.to_string(), name, data))
            .unwrap();
        self.wake
            .recv_timeout(Duration::from_secs(3))
            .expect("事件到达应主动唤醒 UI");
        bridge.poll(
            &mut chat.rooms,
            &mut chat.selected,
            &mut chat.status,
            &mut chat.groups,
        )
    }
}

fn sample_rooms() -> Value {
    json!([{
        "roomId":-7,"roomName":"示例群","index":0,"unreadCount":0,
        "priority":1,"utime":1,"lastMessage":{}
    }])
}

#[test]
fn startup_selects_first_configured_account_unless_user_already_switched() {
    let mut fixture = Fixture::deferred();
    fixture.connect_with(2, sample_rooms());
    assert_eq!(fixture.chat.rooms[fixture.chat.selected].account, 2);
    fixture.connect_with(1, sample_rooms());
    let selected = &fixture.chat.rooms[fixture.chat.selected];
    assert_eq!(
        selected.account, 1,
        "首选账号后到也应切回第一个配置的 Bridge"
    );
    assert_eq!(selected.remote_id, -7);

    // 首选账号尚未加载时，用户已经主动切走：迟到的首选账号不能抢占选择。
    let mut fixture = Fixture::deferred();
    fixture.connect_with(
        2,
        json!([
            {"roomId":-7,"roomName":"示例群","index":0,"unreadCount":0,"priority":1,"utime":1,"lastMessage":{}},
            {"roomId":-8,"roomName":"另一个群","index":1,"unreadCount":0,"priority":1,"utime":2,"lastMessage":{}}
        ]),
    );
    let auto = fixture.chat.selected;
    assert_eq!(
        (
            fixture.chat.rooms[auto].account,
            fixture.chat.rooms[auto].remote_id
        ),
        (2, -8),
        "账号 2 先到时应临时选中它排序后的首个会话"
    );
    let other = fixture
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 2 && room.remote_id == -7)
        .expect("账号 2 的另一个房间应存在");
    // 模拟用户 A→B→A 来回点击：显式选择入口必须结束启动待定，不能靠房间 ID 猜测。
    fixture.chat.select(other);
    fixture.chat.select(auto);
    fixture.connect_with(1, sample_rooms());
    let selected = &fixture.chat.rooms[fixture.chat.selected];
    assert_eq!(
        (selected.account, selected.remote_id),
        (2, -8),
        "用户已主动切换后，迟到的首选账号不应抢占选择"
    );
}

#[test]
fn original_http_endpoints_keep_their_transport_and_api_prefix() {
    let row = |url: &str| {
        format!(
            "[[bridges]]\nname = '演示'\nurl = '{url}'\nprivate_key = '{}'\n",
            "00".repeat(32)
        )
    };
    let http = "http://localhost:1234/prefix/";
    let https = "https://example.invalid:8443/sock%20path?mode=test";
    let mut source = row(http);
    source.push_str(&row(https));
    let config = config::parse(&source).unwrap();
    assert_eq!(config.bridges[0].url, http);
    assert_eq!(config.bridges[1].url, https);

    // 任何启用项出错均应在启动前拒绝整份配置，不能回显地址中的敏感片段。
    for invalid in ["http:///private-marker", "ftp://private-marker.invalid"] {
        let rejected = config::parse(&(source.clone() + &row(invalid)));
        let error = rejected.err().expect("不能把非法地址交给传输层");
        assert!(!error.contains("private-marker"));
    }
    let bad_key = source.replace(&"00".repeat(32), "00");
    assert_eq!(config::parse(&bad_key).err(), Some("Bridge 私钥格式无效"));
}

fn wire(id: &str, seconds: i64) -> Value {
    json!({"_id":id, "username":"示例用户", "senderId":2, "content":"示例", "time":1_700_000_000 + seconds})
}

#[test]
fn queued_groups_bind_to_confirmed_account_not_a_same_numbered_room() {
    use crate::chat::groups::Filter;

    let mut f = Fixture::new();
    f.emit(2, "socketDisconnected", Value::Null);
    f.emit(2, "authSucceed", Value::Null);
    let snapshot = json!([[{"name":"外拍", "rooms":[-7], "includeAllPersonal":true}]]);
    f.emit(2, "setAllChatGroups", snapshot.clone());
    assert!(f.chat.groups.custom(2).is_empty());
    f.emit(2, "onlineData", json!([{"uin":2,"online":true}]));
    assert!(f.chat.groups.custom(1).is_empty());
    let groups = &mut f.chat.groups;
    assert!(groups.select(2, Filter::Custom(0)));
    assert_eq!(
        groups.visible(2, &f.chat.rooms, "", false, Reading::default()),
        [1]
    );
    let mut mention = wire("提醒", 1);
    mention["senderId"] = json!(9);
    mention["at"] = json!(true);
    f.emit(2, "addMessage", json!([{"roomId":-7,"message":mention}]));
    let mention_target = f.chat.rooms[1]
        .mention_target
        .expect("@我消息应记录可跳转的本地消息键");
    assert!(
        f.chat.rooms[1]
            .messages
            .iter()
            .any(|m| m.id == mention_target)
    );
    assert_eq!(
        f.chat
            .groups
            .unread(2, &f.chat.rooms, Filter::Custom(0), Reading::default()),
        1
    );
    f.emit(2, "syncRead", json!([-7]));
    assert!(f.chat.rooms[1].mention_target.is_none());
    mention["_id"] = json!("普通");
    mention["at"] = json!(false);
    f.emit(2, "addMessage", json!([{"roomId":-7,"message":mention}]));
    assert_eq!(
        f.chat
            .groups
            .unread(2, &f.chat.rooms, Filter::Custom(0), Reading::default()),
        0
    );
    f.emit(2, "onlineData", json!([{"uin":3,"online":true}]));
    f.emit(2, "setAllChatGroups", snapshot);
    assert!(f.chat.groups.custom(2).is_empty());
}

#[test]
fn sorting_a_snapshot_keeps_download_settings_with_their_own_group() {
    let mut f = Fixture::new();
    let group = |id: i64, pin: i64| {
        json!({"roomId":id,"roomName":"同名群","priority":1,"utime":1,
        "index":pin,"unreadCount":0,"lastMessage":{}})
    };
    let mut first = group(-7, 0);
    first["autoDownload"] = json!(true);
    first["downloadPath"] = json!("photos");
    f.emit(1, "setAllRooms", json!([[first, group(-8, 1)]]));
    f.emit(1, "updateRoom", json!([group(-7, 0)]));
    let room = |id| {
        f.chat
            .rooms
            .iter()
            .find(|r| r.remote_id == id && r.account == 1)
            .unwrap()
    };
    assert_eq!(room(-7).download_path.as_deref(), Some("photos"));
    assert_eq!(room(-7).auto_download, Some(true));
    assert!(room(-8).download_path.is_none() && room(-8).auto_download.is_none());
}

#[test]
fn room_list_summary_only_previews_rooms_without_validated_messages() {
    let mut f = Fixture::new();
    let listed = |room: i64, content: &str, utime: i64, sender: i64| {
        json!([{
            "roomId":room,"roomName":"示例群","index":0,"unreadCount":0,"priority":1,"utime":utime,
            "lastMessage":{"content":content,"username":"甲","userId":sender,"timestamp":"21:05"}
        }])
    };
    let latest = |f: &Fixture, account: usize, remote: i64| {
        let room = f
            .chat
            .rooms
            .iter()
            .find(|r| r.account == account && r.remote_id == remote)
            .unwrap();
        room.latest().map(|message| {
            (
                message.text.clone(),
                message.author.clone(),
                message.time.clone(),
                message.sender_id,
                room.messages.len(),
            )
        })
    };
    f.emit(
        1,
        "updateRoom",
        listed(-7, "昨晚的照片", 1_700_000_000_000, 1),
    );
    assert_eq!(
        latest(&f, 1, -7),
        Some(("昨晚的照片".into(), "甲".into(), "21:05".into(), 1, 0)),
        "冷启动摘要不能凭空造出一条历史消息"
    );
    let summary_of = |f: &Fixture| {
        f.chat
            .rooms
            .iter()
            .find(|r| r.account == 1 && r.remote_id == -7)
            .and_then(|room| room.snapshot.as_deref())
            .map(|message| message.text.clone())
    };
    assert_eq!(summary_of(&f).as_deref(), Some("昨晚的照片"));
    assert!(
        f.chat
            .rooms
            .iter()
            .all(|r| r.account != 2 || r.snapshot.is_none())
    );

    // 冷启动先拿到摘要、后拉到更旧的历史：旧历史不能把摘要顶掉。
    let mut older = wire("旧历史", -5);
    older["content"] = json!("旧历史");
    f.emit(1, "setMessages", json!([{"roomId":-7,"messages":[older]}]));
    assert_eq!(latest(&f, 1, -7).unwrap().0, "昨晚的照片");

    // 新推送到达后摘要必须让位；随后重放的旧列表也不能把它盖回去。
    let mut pushed = wire("新回复", 1);
    pushed["content"] = json!("新回复");
    f.emit(1, "addMessage", json!([{"roomId":-7,"message":pushed}]));
    assert_eq!(latest(&f, 1, -7).unwrap().0, "新回复");
    f.emit(
        1,
        "updateRoom",
        listed(-7, "昨晚的照片", 1_700_000_000_000, 1),
    );
    f.emit(
        1,
        "setAllRooms",
        listed(-7, "昨晚的照片", 1_700_000_000_000, 1),
    );
    assert_eq!(latest(&f, 1, -7).unwrap().0, "新回复");

    // 撤回后即使再收到同一份旧摘要，也不能把原文复活。
    f.emit(1, "deleteMessage", json!("新回复"));
    assert_eq!(latest(&f, 1, -7).unwrap().0, "消息已撤回");
    f.emit(1, "setAllRooms", listed(-7, "新回复", 1_700_000_000_000, 1));
    assert_eq!(latest(&f, 1, -7).unwrap().0, "消息已撤回");

    // 已知房间撤回的又不是已加载的消息：摘要立即作废，副标题回落占位，同一活跃时间不能盖回来。
    let subtitle = |f: &Fixture, remote: i64| {
        f.chat
            .rooms
            .iter()
            .find(|r| r.account == 1 && r.remote_id == remote)
            .unwrap()
            .subtitle
            .clone()
    };
    f.emit(
        1,
        "updateRoom",
        listed(-9, "待撤回的摘要", 1_700_000_010_000, 2),
    );
    assert_eq!(latest(&f, 1, -9).unwrap().0, "待撤回的摘要");
    f.emit(
        1,
        "deleteMessage",
        json!({"roomId":-9, "messageId":"从未加载"}),
    );
    assert!(latest(&f, 1, -9).is_none());
    assert_eq!(subtitle(&f, -9), "群聊");
    f.emit(
        1,
        "updateRoom",
        listed(-9, "待撤回的摘要", 1_700_000_010_000, 2),
    );
    assert!(latest(&f, 1, -9).is_none());
    f.emit(
        1,
        "updateRoom",
        listed(-9, "新的摘要", 1_700_000_020_000, 2),
    );
    assert_eq!(latest(&f, 1, -9).unwrap().0, "新的摘要");
    // 旧桥可能只广播字符串 ID，且撤回到达时仅加载了更早的历史。
    f.emit(
        1,
        "setMessages",
        json!([{"roomId":-9,"messages":[wire("更早", 1)]}]),
    );
    f.emit(1, "deleteMessage", json!("无法定位的旧版消息"));
    f.emit(
        1,
        "updateRoom",
        listed(-9, "新的摘要", 1_700_000_020_000, 2),
    );
    assert_eq!(latest(&f, 1, -9).unwrap().0, "示例");
}

#[test]
fn first_message_keeps_its_room_and_unread_across_out_of_order_updates() {
    let mut f = Fixture::new();
    f.chat.select(1);
    let arrival = |name: &str, t: i64| {
        let mut m = wire(name, t);
        m["senderId"] = json!(3);
        json!([{"roomId":-9,"message":m}])
    };
    let snapshot = |n: i64| {
        json!({"roomId":-9,"roomName":"新群","index":0,"priority":3,
        "unreadCount":n,"utime":1_700_000_000_000_i64+n*1000,"lastMessage":{}})
    };
    f.emit(2, "addMessage", arrival("首条", 1));
    let first = f
        .chat
        .groups
        .visible(2, &f.chat.rooms, "", false, Reading::default())[0];
    let id = f.chat.rooms[first].id;
    assert_eq!(f.chat.rooms[first].remote_id, -9);
    f.chat.rooms[first].draft.text = "留给新群".into();
    f.emit(2, "updateRoom", json!([snapshot(2)]));
    f.emit(2, "addMessage", arrival("第二条", 2));
    assert_eq!(f.chat.rooms[first].unread, 2);
    f.emit(2, "syncRead", json!([-9]));
    // 当前房间被服务端移除；应回同一账号，不能切到另一个账号的同号会话。
    f.emit(2, "setAllRooms", json!([[snapshot(2)]]));
    let current = f.chat.room();
    assert_eq!((current.id, current.account, current.unread), (id, 2, 0));
    assert_eq!(current.messages[0].remote_id, "首条");
    assert_eq!(current.draft.text, "留给新群");
}

#[test]
fn same_room_and_message_ids_stay_separate_across_accounts_and_page_overlap() {
    let mut f = Fixture::new();
    assert_ne!(f.chat.rooms[0].id, f.chat.rooms[1].id);
    assert!(matches!(
        f.first.try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    f.emit(
        2,
        "addMessage",
        json!([{"roomId":-7,"message":wire("共享", 2)}]),
    );
    assert!(f.chat.room().messages.is_empty());
    f.chat.select(1);
    assert!(matches!(
        f.second.try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    let snapshot =
        json!([{"roomId":-7, "latestFetch":true, "messages":[wire("甲",1),wire("共享",2)]}]);
    f.emit(1, "setMessages", snapshot.clone());
    f.emit(2, "setMessages", snapshot);
    assert!(!f.chat.rooms[0].messages[1].mine);
    assert!(f.chat.room().messages[1].mine);
    f.chat.load_older();
    f.chat.load_older();
    assert!(
        matches!(f.second.try_recv(), Ok(IcaCommand::FetchOlderMessages {room_id:-7,before_time:1_700_000_001_000,before_id}) if before_id=="甲")
    );
    assert!(f.second.try_recv().is_err());
    // 提交失败不等于空页；允许再次上翻，旧请求的超时不能结算新页。
    f.emit(
        2,
        "commandFailed",
        json!({"roomId": -7, "kind": "fetchOlderMessages"}),
    );
    assert!(!f.chat.room().loading && f.chat.room().has_older);
    f.chat.load_older();
    assert!(matches!(
        f.second.try_recv(),
        Ok(IcaCommand::FetchOlderMessages { .. })
    ));
    f.emit(
        2,
        "commandFailed",
        json!({"roomId": -7, "kind": "olderTimeout", "request": 1}),
    );
    assert!(f.chat.room().loading);
    // 其他设备同步的首屏不能消费本地尚在等待中的前插请求。
    f.emit(
        2,
        "setMessages",
        json!([{"roomId":-7, "messages":[wire("共享",2)]}]),
    );
    assert!(f.chat.room().loading);
    f.emit(
        2,
        "appendOlderMessages",
        json!([{"roomId":-7,"messages":[wire("旧",1),wire("甲",1)]}]),
    );
    assert_eq!(
        f.chat
            .room()
            .messages
            .iter()
            .map(|m| m.remote_id.as_str())
            .collect::<Vec<_>>(),
        ["旧", "甲", "共享"]
    );
    assert_eq!(f.chat.rooms[0].messages.len(), 2);
    // 即使协议消息 ID 与房间号都相同，另一账号的引用也不能带入当前发送。
    let reply = Message {
        text: "引用回复".into(),
        ..Default::default()
    };
    f.chat.rooms[1].reply = Some(f.chat.rooms[0].messages[1].clone());
    assert!(!f.chat.send(reply.clone()));
    assert!(f.first.try_recv().is_err() && f.second.try_recv().is_err());
    f.chat.room_mut().reply = Some(f.chat.room().messages[2].clone());
    assert!(f.chat.send(reply));
    assert!(
        matches!(f.second.try_recv(), Ok(IcaCommand::SendMessage(m)) if m.reply_to.as_ref().is_some_and(|r| r.msg_id == "共享"))
    );
    f.chat.room_mut().draft.text = "旧草稿".into();
    let bridge = f.chat.bridge.as_ref().unwrap();
    assert_eq!(bridge.account_label(1), "同名 · 1");
    assert_eq!(bridge.account_label(2), "同名 · 2");
    assert_eq!(bridge.account_display_name(1), Some("同名"));
    assert_eq!(bridge.account_display_name(2), Some("同名"));
    f.emit(2, "socketDisconnected", Value::Null);
    f.emit(1, "onlineData", json!([{"uin":1,"online":true}]));
    let bridge = f.chat.bridge.as_ref().unwrap();
    assert_eq!(bridge.connection(1), "在线");
    assert!(bridge.connection(2).contains("中断"));
    assert!(bridge.needs_reconnect(2));
    f.emit(2, "socketReconnectExhausted", Value::Null);
    assert_eq!(
        f.chat.bridge.as_ref().unwrap().connection(2),
        "重连已达上限，请检查服务并重新启动"
    );
    assert!(f.chat.bridge.as_ref().unwrap().needs_reconnect(2));
    f.emit(2, "authSucceed", Value::Null);
    let late = json!([{"roomId":-7, "message":wire("迟到", 5)}]);
    f.emit(2, "addMessage", late.clone());
    assert_eq!(f.chat.room().messages.len(), 3);
    assert!(f.emit(2, "onlineData", json!([{"uin":3,"online":true}])));
    f.emit(2, "setAllRooms", json!([[{"roomId":-7,"roomName":"新账号","index":0,"unreadCount":0,"priority":1,"utime":1,"lastMessage":{}}]]));
    f.emit(2, "addMessage", late);
    assert_eq!(f.chat.rooms.len(), 1);
    assert_eq!(f.chat.room().account, 1);
    assert!(f.chat.room().draft.is_empty());
}

#[test]
fn interrupted_latest_history_requires_manual_retry_without_blocking_other_rooms() {
    let mut f = Fixture::new();
    let index = f.chat.selected;
    assert!(matches!(
        f.first.try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));

    // 同会话的旁路广播不能结算本机首屏，否则断线后又会自动拉取整页。
    f.emit(1, "setMessages", json!([{"roomId":-7,"messages":[]}]));
    assert!(f.chat.rooms[index].loading);
    // 主窗在线刷新、独立窗刷新和无首屏的上翻都不能再次触发同一命令。
    for _ in 0..2 {
        f.emit(1, "socketDisconnected", Value::Null);
        f.emit(1, "socketConnecting", Value::Null);
        f.connect_with(1, sample_rooms());
        f.chat.fetch(index, false);
        f.chat.load_older_at(index);
        assert!(f.first.try_recv().is_err());
        assert!(!f.chat.rooms[index].loading);
    }

    // 同账号的另一会话、另一个账号的同号会话和当前会话的发送都不受影响。
    let other = f.chat.open_room(1, -8, "另一会话".into()).unwrap();
    assert!(matches!(
        f.first.try_recv(),
        Ok(IcaCommand::FetchMessages(-8))
    ));
    f.chat.select(1);
    assert!(matches!(
        f.second.try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    f.chat.select(index);
    assert!(f.chat.send(Message {
        text: "正常发送".into(),
        ..Default::default()
    }));
    assert!(matches!(f.first.try_recv(), Ok(IcaCommand::SendMessage(_))));

    // 即使受保护的同类会话更活跃，启动补拉也应跳过它。
    f.emit(
        1,
        "setMessages",
        json!([{"roomId":-8,"latestFetch":true,"messages":[]}]),
    );
    let now = chrono::Local::now().timestamp_millis();
    f.chat.rooms[index].activity_ms = now;
    f.chat.rooms[other].activity_ms = now - 1;
    f.chat.preferences.reading.fetch_history_on_start = true;
    crate::chat::history::auto_fetch::tick(&mut f.chat);
    assert!(matches!(
        f.first.try_recv(),
        Ok(IcaCommand::FetchLatestHistory { room_id: -8, .. })
    ));

    // 显式重试只发小页；不支持窄页的 Bridge 回报失败后，不回落到完整页。
    f.chat.retry_latest_history(index);
    f.chat.retry_latest_history(index);
    let Ok(IcaCommand::FetchRecentCompact {
        room_id: -7,
        request_id: first,
    }) = f.first.try_recv()
    else {
        panic!("应请求最近一条")
    };
    assert!(f.first.try_recv().is_err());
    f.emit(
        1,
        "commandFailed",
        json!({"roomId":-7,"kind":"fetchRecentCompact", "request":first}),
    );
    f.chat.fetch(index, false);
    assert!(f.first.try_recv().is_err() && !f.chat.rooms[index].loading);
    f.chat.retry_latest_history(index);
    let Ok(IcaCommand::FetchRecentCompact {
        room_id: -7,
        request_id: old,
    }) = f.first.try_recv()
    else {
        panic!("应可重试")
    };
    f.emit(1, "setOffline", Value::Null);
    f.emit(
        1,
        "setMessages",
        json!([{"roomId":-7,"messages":[wire("断线后迟到",2)],"compact":true,"compactRequest":old}]),
    );
    f.connect_with(1, sample_rooms());
    f.chat.retry_latest_history(index);
    let Ok(IcaCommand::FetchRecentCompact {
        room_id: -7,
        request_id,
    }) = f.first.try_recv()
    else {
        panic!("原账号应可恢复")
    };
    f.emit(
        1,
        "commandFailed",
        json!({"roomId":-7,"kind":"fetchMessages","latestFetch":true}),
    );
    f.emit(
        1,
        "commandFailed",
        json!({"roomId":-7,"kind":"fetchRecentCompact", "request":old}),
    );
    f.emit(
        1,
        "setMessages",
        json!([{"roomId":-7,"messages":[wire("旧代",2)],"compact":true,"compactRequest":old}]),
    );
    f.emit(1, "setMessages", json!([{"roomId":-7,"messages":[]}]));
    assert!(f.chat.rooms[index].loading && f.chat.rooms[index].messages.is_empty());
    f.emit(
        1,
        "addMessage",
        json!([{"roomId":-7,"message":wire("较早已加载",1)}]),
    );
    // 同一 Socket 暂时缺少身份时保持门禁，不提前合入，也不丢掉匹配的成功回执。
    f.emit(1, "onlineData", json!([{"online":true}]));
    f.emit(
        1,
        "setMessages",
        json!([{"roomId":-7,"messages":[wire("恢复",3)],"compact":true,"compactRequest":request_id}]),
    );
    assert!(f.chat.rooms[index].loading && f.chat.rooms[index].messages.len() == 1);
    f.emit(1, "onlineData", json!([{"uin":1,"online":true}]));
    let room = &f.chat.rooms[index];
    assert!(!room.loading);
    let latest = room.messages.last().unwrap();
    assert_eq!(latest.remote_id, "恢复");
    assert!(room.lookup.gap_before(latest.id));
    f.chat.load_older_at(index);
    assert!(matches!(
        f.first.try_recv(),
        Ok(IcaCommand::FetchOlderCompact { room_id: -7, before_id, count: 10, .. }) if before_id == "较早已加载"
    ));
    f.emit(1, "socketDisconnected", Value::Null);
    f.connect_with(1, sample_rooms());
    assert!(f.first.try_recv().is_err());
    assert_eq!(
        f.chat.rooms[index].messages.last().unwrap().remote_id,
        "恢复"
    );

    // 上翻途中断线后，仍从同一游标缩小到 5 条；迟到的小页不能结束本次请求。
    f.chat.retry_latest_history(index);
    let Ok(IcaCommand::FetchRecentCompact { request_id, .. }) = f.first.try_recv() else {
        panic!("应能手动恢复")
    };
    f.emit(1, "setMessages", json!([{"roomId":-7,"messages":[wire("恢复",3)],"compact":true,"compactRequest":request_id}]));
    f.chat.load_older_at(index);
    let Ok(IcaCommand::FetchOlderCompact {
        count: 5,
        before_id,
        request_id,
        ..
    }) = f.first.try_recv()
    else {
        panic!("上翻断线后应继续缩小分页")
    };
    assert_eq!(before_id, "较早已加载");
    f.emit(
        1,
        "appendOlderMessages",
        json!([{"roomId":-7,"request":request_id-1,"messages":[]}]),
    );
    assert!(f.chat.rooms[index].loading);
    f.emit(
        1,
        "appendOlderMessages",
        json!([{"roomId":-7,"request":request_id,"messages":[wire("更早",0)]}]),
    );
    assert_eq!(f.chat.rooms[index].messages[0].remote_id, "更早");

    // 同号房间的普通首屏正常完成后，稳定重连仍会自动取首屏。
    f.emit(
        2,
        "setMessages",
        json!([{"roomId":-7,"latestFetch":true,"messages":[]}]),
    );
    f.chat.select(1);
    f.emit(2, "socketDisconnected", Value::Null);
    f.connect_with(2, sample_rooms());
    assert!(matches!(
        f.second.try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    assert!(f.second.try_recv().is_err());

    // 另一账号的在途首屏若等到的是不同 UIN，整条连接连同暂存页一起作废。
    f.emit(2, "onlineData", json!([{"online":true}]));
    f.emit(
        2,
        "setMessages",
        json!([{"roomId":-7,"latestFetch":true,"messages":[wire("不同身份",4)]}]),
    );
    f.emit(2, "onlineData", json!([{"uin":3,"online":true}]));
    assert!(f.chat.rooms.iter().all(|room| room.account != 2));
    assert_eq!(f.chat.room().messages.last().unwrap().remote_id, "恢复");
}

#[test]
fn legacy_fetch_history_set_messages_completes_nonempty_initial_page() {
    let mut f = Fixture::new();
    let index = f.chat.selected;
    let _ = f.first.try_recv();

    // 旧版 Bridge 的 fetchHistory 回执没有 latestFetch 标记，但会返回非空 setMessages。
    // 这仍应结束首屏 loading，否则 OHOS/桌面都会永久停在“正在加载更早消息”。
    f.emit(
        1,
        "setMessages",
        json!([{"roomId":-7,"messages":[wire("旧版回执", 1)]}]),
    );

    assert!(!f.chat.rooms[index].loading);
    assert_eq!(f.chat.rooms[index].messages[0].remote_id, "旧版回执");
}

#[test]
fn one_submission_one_command_and_no_replay_on_failure_or_disconnect() {
    let mut f = Fixture::new();
    // 未打开会话收到的空广播不是首屏回执，首次切入仍要取页。
    f.emit(2, "setMessages", json!([{"roomId":-7,"messages":[]}]));
    f.chat.select(1);
    let _ = f.first.try_recv();
    assert!(matches!(
        f.second.try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    // 本场景断线时只有发送在途，普通首屏已结算，应走健康重连。
    f.emit(
        2,
        "setMessages",
        json!([{"roomId":-7,"latestFetch":true,"messages":[]}]),
    );
    let message = Message {
        text: "待发消息".into(),
        ..Default::default()
    };
    assert!(f.chat.send(message.clone()));
    assert!(f.chat.room().messages.is_empty());
    assert!(
        matches!(f.second.try_recv(),Ok(IcaCommand::SendMessage(m)) if m.room_id == -7 && m.content == message.text)
    );
    f.chat.select(0);
    let failed = json!({"kind":"sendMessage", "roomId":-7, "message":"模拟敏感错误"});
    f.emit(2, "commandFailed", failed.clone());
    assert!(!f.chat.status.contains("模拟敏感错误"));
    assert_eq!(f.chat.rooms[1].draft.text, message.text);
    assert!(f.chat.room().draft.is_empty());
    f.chat.select(1);
    assert!(f.chat.send(message.clone()));
    assert!(matches!(
        f.second.try_recv(),
        Ok(IcaCommand::SendMessage(_))
    ));
    f.chat.room_mut().draft.text = "新输入".into();
    f.emit(2, "commandFailed", failed);
    assert_eq!(f.chat.room().draft.text, "新输入");
    f.emit(2, "socketDisconnected", Value::Null);
    assert!(!f.chat.send(message.clone()));
    assert!(f.first.try_recv().is_err() && f.second.try_recv().is_err());
    // 只完成了服务鉴权，尚未确认当前登录账号时不能沿用旧身份发送。
    f.emit(2, "authSucceed", Value::Null);
    assert!(!f.chat.send(message));
    assert!(f.second.try_recv().is_err());
    f.emit(
        2,
        "addMessage",
        json!([{"roomId":-7,"message":wire("同账号",3)}]),
    );
    assert!(f.chat.room().messages.is_empty());
    f.emit(2, "onlineData", json!([{"uin":2,"online":true}]));
    assert!(f.chat.room().messages[0].mine);
    assert_eq!(f.chat.room().draft.text, "新输入");
    assert!(matches!(
        f.second.try_recv(),
        Ok(IcaCommand::FetchMessages(-7))
    ));
    assert!(f.second.try_recv().is_err());
}

#[test]
fn single_picture_reply_keeps_text_and_file_references_in_one_room_command() {
    let mut f = Fixture::new();
    f.chat.select(1);
    let _ = f.first.try_recv();
    let _ = f.second.try_recv();
    let mut source = wire("图文原消息", 1);
    source["files"] = json!([
        {"type":"text/plain", "name":"札记.txt"},
        {"type":"image", "url":"https://example.invalid/never-request"},
        {"type":"IMAGE/png", "url":"data:image/png;base64,AQID"}
    ]);
    source["file"] = source["files"][2].clone();
    f.emit(2, "addMessage", json!([{"roomId":-7,"message":source}]));
    let original = &f.chat.room().messages[0];
    assert_eq!(original.file.as_deref(), Some("札记.txt"));
    assert_eq!(original.images.len(), 2);
    assert!(original.images[0].remote.is_none() && original.images[0].error.is_some());
    assert!(original.images[1].bytes.is_some());
    f.chat.room_mut().reply = Some(original.as_reference());
    let bytes = include_bytes!("../../app/demo/city.png").as_slice();
    let mut outbound = Message {
        text: "这张是桥边的晚霞".into(),
        images: vec![Picture::local(bytes), Picture::default()],
        ..Default::default()
    };
    // 失败时不能丢弃坏图后偷偷提交余下内容，也不能消耗引用。
    assert!(!f.chat.send(outbound.clone()));
    assert!(f.second.try_recv().is_err());
    outbound.images.pop();
    assert!(f.chat.send(outbound));
    let IcaCommand::SendImageMessage {
        room_id,
        content,
        reply_to: Some(reply),
        image_type,
        image_data,
        ..
    } = f.second.try_recv().unwrap()
    else {
        panic!("图文回复必须作为单条命令提交")
    };
    assert_eq!((room_id, content.as_str()), (-7, "这张是桥边的晚霞"));
    assert_eq!(image_type, "image/png");
    assert_eq!(image_data.as_ref(), bytes);
    assert_eq!(reply.msg_id, "图文原消息");
    assert_eq!(reply.sender_name, "示例用户");
    assert_eq!(reply.files.len(), 3);
    assert!(reply.files.iter().all(|entry| entry.url.is_empty()));
    assert!(f.first.try_recv().is_err() && f.second.try_recv().is_err());
}

#[test]
fn empty_recall_row_accepts_a_later_photo_and_explicit_false_masks_it_again() {
    let mut f = Fixture::new();
    let mut marker = wire("照片", 1);
    marker["deleted"] = json!(true);
    marker["content"] = json!("");
    marker["recallInfo"] = json!({"time":123});
    f.emit(1, "setMessages", json!([{"roomId":-7,"messages":[marker]}]));
    let empty = &f.chat.room().messages[0];
    assert!(!empty.can_reveal_recall() && empty.original_text.is_none());
    let local = empty.id;
    let mut photo = wire("照片", 1);
    photo["content"] = json!("");
    photo["file"] =
        json!({"type":"image/webp","url":"data:image/webp;base64,AQID","width":96,"height":96});
    f.emit(1, "setMessages", json!([{"roomId":-7,"messages":[photo]}]));
    let row = &f.chat.room().messages[0];
    assert_eq!(row.id, local);
    assert!(row.can_reveal_recall() && row.images[0].sticker);
    assert_eq!(row.recall_info.as_ref().unwrap().time, Some(123));
    f.emit(1, "revealMessage", json!({"roomId":-7,"messageId":"照片"}));
    assert!(!f.chat.room().messages[0].system);
    marker["reveal"] = json!(false);
    f.emit(1, "addMessage", json!([{"roomId":-7,"message":marker}]));
    let row = &f.chat.room().messages[0];
    assert!(row.system && row.can_reveal_recall() && row.images[0].sticker);
}

#[test]
fn stale_history_and_replayed_messages_cannot_restore_hidden_media_or_quotes() {
    let mut f = Fixture::new();
    let mut photo = wire("图片", 1);
    photo["file"] = json!({"type":"image", "url":"data:image/png;base64,AQID"});
    let mut quote = wire("引用", 2);
    quote["replyMessage"] = json!({"_id":"图片", "content":"旧内容", "username":"甲"});
    let snapshot = json!([{"roomId":-7,"messages":[photo,quote]}]);
    f.emit(1, "setMessages", snapshot.clone());
    f.emit(2, "setMessages", snapshot.clone());
    let original = f.chat.room().messages[0].clone();
    assert!(original.images[0].bytes.is_some() && f.chat.room().messages[1].quote.is_some());
    f.chat.room_mut().reply = Some(original.clone());

    let mut hidden = snapshot.clone();
    hidden[0]["messages"][0]["hide"] = json!(true);
    assert!(f.emit(1, "setMessages", hidden));
    assert!(f.chat.room().reply.is_none());
    f.emit(1, "addMessage", json!([{"roomId":-7,"message":photo}]));
    f.emit(1, "setMessages", snapshot);
    let messages = &f.chat.room().messages;
    assert_eq!(messages[0].id, original.id);
    assert!(messages[0].system && messages[0].images.is_empty() && messages[1].quote.is_none());
    assert!(f.chat.rooms[1].messages[0].images[0].bytes.is_some());
    photo["_id"] = json!("闪照");
    photo["flash"] = json!(true);
    f.emit(1, "addMessage", json!([{"roomId":-7,"message":photo}]));
    let last = f.chat.room().messages.last().unwrap();
    assert!(last.system && last.images.is_empty() && !last.text.contains("示例"));
}

#[test]
fn room_dispatch_never_borrows_another_connection_and_delivery_is_bounded() {
    let mut f = Fixture::new();
    let _ = f.first.try_recv();
    let _ = f.second.try_recv();
    let initial = f.chat.bridge.as_mut().unwrap().drain_raw_events();
    assert!(!initial.is_empty());

    let index = f
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 2)
        .unwrap();
    assert!(f.chat.submit_to_room(index, IcaCommand::FetchMessages(-20)));
    assert!(matches!(
        f.second.try_recv(),
        Ok(IcaCommand::FetchMessages(-20))
    ));
    assert!(f.first.try_recv().is_err());
    // 队列受 MAX_RAW_EVENTS 上限保护，且断线会清掉对应账号的待消费事件并拒绝派发。
    for i in 0..(MAX_RAW_EVENTS + 5) {
        let event = BridgeEvent::from_protocol("2", "customNotice", json!({"seq": i}));
        let bridge = f.chat.bridge.as_mut().unwrap();
        bridge.apply(
            event,
            &mut f.chat.rooms,
            &mut f.chat.selected,
            &mut f.chat.status,
            &mut f.chat.groups,
        );
    }
    let drained = f.chat.bridge.as_mut().unwrap().drain_raw_events();
    assert_eq!(drained.len(), MAX_RAW_EVENTS);
    assert_eq!(drained[0].0, 2);
    let Delivery::Event(first) = &drained[0].2 else {
        panic!()
    };
    assert_eq!(first.payload()["seq"], json!(5));

    f.emit(2, "customNotice", json!({"seq": "before-disconnect"}));
    f.emit(2, "socketDisconnected", Value::Null);
    assert!(!f.chat.submit_to_room(
        index,
        IcaCommand::SendRawMessage {
            room_id: -20,
            content: json!([])
        }
    ));
    assert!(f.first.try_recv().is_err());
    assert!(
        f.chat
            .bridge
            .as_mut()
            .unwrap()
            .drain_raw_events()
            .iter()
            .all(|(_, uin, _)| *uin != 2)
    );
}

#[test]
fn embedded_photo_over_cache_limit_keeps_original_and_renders_in_chat() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    // 有效图片尾部追加填充，复现大于旧内嵌上限而无需分配大幅面像素。
    let mut bytes = include_bytes!("../../app/demo/city.png").to_vec();
    bytes.resize((16 << 20) + 1, 0);
    let file = crate::ica::types::files::MessageFile {
        file_type: "image/png".into(),
        url: format!("data:image/png;base64,{}", STANDARD.encode(&bytes)),
        ..Default::default()
    };
    let mut message = Message::default();
    messages::apply_files(&mut message, vec![file]);
    let photo = message.images[0]
        .bytes
        .as_ref()
        .expect("聊天内嵌图不应被缓存上限拦截");
    assert!(photo.as_ref() == bytes);
    assert!(crate::media::Thumbnails::default().get(photo).is_some());
}

#[test]
fn sticker_metadata_and_send_channel_follow_the_sticker_flag() {
    let mut f = Fixture::new();
    f.chat.select(1);
    let _ = f.first.try_recv();
    let _ = f.second.try_recv();

    // 入站附件按类型与尺寸区分表情：大 GIF 录屏留在图片，贴图和小图作为表情。
    let mut source = wire("混合附件", 1);
    source["files"] = json!([
        {"type":"text/plain", "name":"说明.txt"},
        {"type":"image/gif", "url":"data:image/gif;base64,AQID", "width":1280, "height":720},
        {"type":"image/png", "url":"data:image/png;base64,AQID", "subType":"sticker"},
        {"type":"image/webp", "url":"data:image/webp;base64,AQID", "width":128, "height":128}
    ]);
    f.emit(2, "addMessage", json!([{"roomId":-7,"message":source}]));
    let pictures = &f.chat.room().messages[0].images;
    assert!(!pictures[0].sticker, "大尺寸 GIF 录屏应留在图片中");
    assert!(pictures[1].sticker && pictures[2].sticker);

    // 单张表情图走 as_sticker 通道并原样保留字节。
    let sticker_bytes = include_bytes!("../../app/demo/city.png").as_slice();
    let mut sticker = Picture::local(sticker_bytes);
    sticker.sticker = true;
    assert!(f.chat.send(Message {
        images: vec![sticker.clone()],
        ..Default::default()
    }));
    let IcaCommand::SendImageMessage {
        as_sticker,
        image_data,
        ..
    } = f.second.try_recv().unwrap()
    else {
        panic!("单图必须作为一条图片命令提交")
    };
    assert!(as_sticker, "贴图库的图要走 as_sticker 通道");
    assert_eq!(image_data.as_ref(), sticker_bytes);

    // 普通图片走普通通道；多图即使含表情也走无 as_sticker 语义的多图命令。
    let photo = Picture::local(include_bytes!("../../app/demo/lake.png").as_slice());
    assert!(f.chat.send(Message {
        images: vec![photo.clone()],
        ..Default::default()
    }));
    let IcaCommand::SendImageMessage { as_sticker, .. } = f.second.try_recv().unwrap() else {
        panic!("单图必须作为一条图片命令提交")
    };
    assert!(!as_sticker, "普通图片不能占用表情通道");
    assert!(f.chat.send(Message {
        images: vec![sticker, photo],
        ..Default::default()
    }));
    let IcaCommand::SendMultiImageMessage { images, .. } = f.second.try_recv().unwrap() else {
        panic!("多图必须作为一条多图命令提交")
    };
    assert_eq!(images.len(), 2);

    // 复制消息到编辑区后发送：表情仍是表情，普通图片不会被尺寸启发式改成表情。
    let shared = include_bytes!("../../app/demo/city.png").as_slice();
    let plain = Picture::local(shared);
    let sticker = Picture {
        sticker: true,
        ..Picture::local(shared)
    };
    for (source, expected) in [(plain, false), (sticker, true)] {
        let mut draft = crate::chat::composer::Draft::default();
        draft
            .copy_from(String::new(), &[source], None, false)
            .unwrap();
        assert!(f.chat.send(draft.message_parts()));
        let IcaCommand::SendImageMessage { as_sticker, .. } = f.second.try_recv().unwrap() else {
            panic!("单图必须作为一条图片命令提交")
        };
        assert_eq!(as_sticker, expected);
    }
}

#[test]
fn shared_gateway_tracks_directory_submits_handles_and_publishes_confirmed_inbound() {
    use crate::bridge::gateway::SubmitError;
    use crate::ica::{IcaCommand, NoticerSendPayload};

    let mut f = Fixture::new();
    f.emit(1, "authSucceed", Value::Null);
    let mut inbound = f.chat.bridge.as_ref().unwrap().gateway.attach_inbound();
    {
        let gateway = &f.chat.bridge.as_ref().unwrap().gateway;
        assert!(gateway.ready(1));
        assert_eq!(gateway.uin(1), Some(1));
        assert!(gateway.contains_room(1, -7));
    }
    // updateRoom 旁路补进完整目录；不依赖 Session.rooms 或 raw_events。
    f.emit(
        1,
        "updateRoom",
        json!([{"roomId":-8,"roomName":"二号群","index":0,"priority":3,"unreadCount":0,"utime":2,"lastMessage":{}}]),
    );
    assert!(f.chat.bridge.as_ref().unwrap().gateway.contains_room(1, -8));

    // 发送网关取当前代际句柄，经模拟命令通道提交。
    let payload = NoticerSendPayload {
        room_id: -7,
        content: "提醒".to_string(),
        images: Vec::new(),
        as_sticker: false,
    };
    let receipt = f
        .chat
        .bridge
        .as_ref()
        .unwrap()
        .gateway
        .submit(1, payload)
        .unwrap();
    let mut delivered = false;
    while let Ok(command) = f.first.try_recv() {
        if let IcaCommand::SendNoticerMessage { payload, result_tx } = command {
            assert_eq!(payload.room_id, -7);
            result_tx.send(Ok(())).unwrap();
            delivered = true;
        }
    }
    assert!(delivered, "网关提交的命令应进入当前句柄通道");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    assert_eq!(runtime.block_on(receipt).unwrap(), Ok(()));

    // 入站旁路包含自发回显与字段、reply 以及撤回/隐藏/系统标记。
    f.emit(
        1,
        "addMessage",
        json!([{"roomId":-7,"message":{
            "_id":"m1","senderId":1,"username":"我","content":"回显",
            "replyMessage":{"_id":"q1","content":"问题","username":"提问者"},
            "time":1_700_000_000
        }}]),
    );
    let message = inbound.try_recv().expect("已确认账号的入站消息应投递");
    assert_eq!(message.account, 1);
    assert_eq!(message.msg_id, "m1");
    assert_eq!(message.room_id, -7);
    assert_eq!(message.sender_id, 1);
    assert_eq!(message.sender_name, "我");
    assert_eq!(message.content, "回显");
    let reply = message.reply.expect("应包含 reply 摘要");
    assert_eq!(
        (reply.msg_id.as_str(), reply.content.as_str()),
        ("q1", "问题")
    );
    assert!(!message.recalled && !message.hidden && !message.system);

    // 断线清空就绪状态与句柄：submit 立即失败；未确认期间暂存的 addMessage 不提前投递。
    f.emit(1, "authFailed", Value::Null);
    {
        let gateway = &f.chat.bridge.as_ref().unwrap().gateway;
        assert!(!gateway.ready(1));
        let payload = NoticerSendPayload {
            room_id: -7,
            content: "断线".to_string(),
            images: Vec::new(),
            as_sticker: false,
        };
        assert!(matches!(
            gateway.submit(1, payload),
            Err(SubmitError::NotReady)
        ));
    }
    f.emit(
        1,
        "addMessage",
        json!([{"roomId":-7,"message":{
            "_id":"m2","senderId":2,"username":"对端","content":"等待中","time":1_700_000_001
        }}]),
    );
    assert!(
        inbound.try_recv().is_err(),
        "身份未确认的暂存消息不能提前旁路"
    );
    f.emit(1, "onlineData", json!([{"uin":1,"online":true}]));
    let replayed = inbound.try_recv().expect("身份确认重放后应投递");
    assert_eq!(replayed.msg_id, "m2");

    // 重新鉴权并同步目录后，当前句柄重新安装，可继续提交。
    f.emit(1, "authSucceed", Value::Null);
    f.emit(
        1,
        "setAllRooms",
        json!([[{"roomId":-7,"roomName":"示例群","index":0,"unreadCount":0,"priority":1,"utime":1,"lastMessage":{}}]]),
    );
    assert!(f.chat.bridge.as_ref().unwrap().gateway.ready(1));
    let receipt = f
        .chat
        .bridge
        .as_ref()
        .unwrap()
        .gateway
        .submit(
            1,
            NoticerSendPayload {
                room_id: -7,
                content: "重连".to_string(),
                images: Vec::new(),
                as_sticker: false,
            },
        )
        .unwrap();
    drop(receipt);
    let mut redelivered = false;
    while let Ok(command) = f.first.try_recv() {
        if let IcaCommand::SendNoticerMessage { result_tx, .. } = command {
            let _ = result_tx.send(Ok(()));
            redelivered = true;
        }
    }
    assert!(redelivered, "重连后应重新安装可提交的当前代际句柄");
}

#[test]
fn early_recall_then_removal_clears_snapshot_reply_and_retained_media() {
    let mut f = Fixture::new();
    let mut rooms = sample_rooms();
    rooms[0]["lastMessage"] = json!({"content":"未验证的摘要"});
    f.emit(1, "setAllRooms", json!([rooms]));
    assert!(f.chat.room().snapshot.is_some());
    f.emit(
        1,
        "renewMessage",
        json!({"roomId":-7,"messageId":8,"message":{"deleted":1,"reveal":0}}),
    );
    assert!(f.chat.room().snapshot.is_none());
    let mut body = wire("8", 1);
    body["_id"] = json!(8);
    body["files"] = json!([{"type":"image/png","url":"data:image/png;base64,AQID","order":0}]);
    body["file"] = json!({"type":"image/png","url":"data:image/png;base64,AQID"});
    f.emit(1, "setMessages", json!([{"roomId":-7,"messages":[body]}]));
    assert!(f.chat.room().messages[0].recalled());
    f.emit(1, "revealMessage", json!({"roomId":-7,"messageId":8}));
    assert_eq!(f.chat.room().messages[0].images.len(), 1);
    let mut quote = wire("9", 2);
    quote["replyMessage"] = json!({"_id":8,"username":"甲","content":"引用原文"});
    f.emit(1, "addMessage", json!([{"roomId":-7,"message":quote}]));
    f.chat.room_mut().reply = Some(f.chat.room().messages[0].as_reference());
    assert!(f.chat.room().messages[1].quote.is_some());
    f.emit(1, "removeMessages", json!({"roomId":-7,"messageIds":[8]}));
    f.chat.route_updates();
    let room = f.chat.room();
    assert!(room.reply.is_none() && room.messages.len() == 1 && room.messages[0].quote.is_none());
}

#[test]
fn restoring_revealed_recall_returns_to_recalled_placeholder_without_hiding() {
    let mut f = Fixture::new();
    let mut body = wire("recall", 1);
    body["_id"] = json!("recall");
    body["content"] = json!("撤回前正文");
    f.emit(1, "addMessage", json!([{"roomId":-7,"message":body}]));
    f.emit(
        1,
        "renewMessage",
        json!({"roomId":-7,"messageId":"recall","message":{"deleted":1,"reveal":0}}),
    );
    f.emit(
        1,
        "revealMessage",
        json!({"roomId":-7,"messageId":"recall"}),
    );
    assert!(f.chat.room().messages[0].visibility.reveal);

    let index = f.chat.selected;
    let room = &mut f.chat.rooms[index];
    assert!(
        f.chat
            .bridge
            .as_mut()
            .unwrap()
            .restore_recalled(room, "recall")
    );
    let row = &f.chat.rooms[index].messages[0];
    assert!(row.visibility.deleted && !row.visibility.reveal && !row.visibility.hide);
    assert!(row.recalled());
}

#[test]
fn failed_hide_retains_intervening_recall_and_resets_inflight_image() {
    let mut f = Fixture::new();
    let mut photo = wire("pic", 1);
    photo["file"] = json!({"type":"image/jpeg","url":"https://gchat.qpic.cn/download?fileid=demo"});
    f.emit(1, "addMessage", json!([{"roomId":-7,"message":photo}]));
    let index = f.chat.selected;
    let room = &mut f.chat.rooms[index];
    room.messages[0].images[0].loading = true;
    f.chat
        .bridge
        .as_mut()
        .unwrap()
        .stage_visibility(room, "pic", false);
    f.emit(
        1,
        "renewMessage",
        json!({"roomId":-7,"messageId":"pic","message":{"deleted":1,"reveal":0}}),
    );
    let room = &mut f.chat.rooms[index];
    f.chat
        .bridge
        .as_mut()
        .unwrap()
        .finish_visibility(room, "pic", false);
    let row = &room.messages[0];
    assert!(row.can_reveal_recall() && !row.images[0].loading);
    f.emit(1, "revealMessage", json!("pic"));
    assert!(crate::chat::history::auto_ready(
        &f.chat.room().messages[0].images[0]
    ));
}

#[test]
fn late_send_failures_report_on_source_account_without_settling_unrelated_raw_pending() {
    let mut f = Fixture::new();
    let second_room = f
        .chat
        .rooms
        .iter()
        .position(|room| room.account == 2 && room.remote_id == -7)
        .expect("账号 2 的示例会话应存在");
    f.chat.select(second_room);
    while f.second.try_recv().is_ok() {}
    let marker = "[QLottie: 1,311]";
    assert!(f.chat.send(Message {
        text: marker.into(),
        ..Default::default()
    }));
    let IcaCommand::SendRawMessageTracked {
        room_id: -7,
        receipt,
        ..
    } = f.second.try_recv().expect("应提交 raw 待核命令")
    else {
        panic!("文字待核副本必须携带回执号");
    };

    // 合并转发在发送通道被拒绝时只提示来源账号，不向界面透传底层错误文本。
    f.emit(
        2,
        "commandFailed",
        json!({"kind":"makeForward","roomId":-7,"message":"模拟敏感底层错误"}),
    );
    assert_eq!(f.chat.status, "账号 2 · 合并转发提交失败，请检查连接后重试");
    assert!(!f.chat.status.contains("模拟敏感底层错误"));

    // 同房间号的另一账号收到无回执 raw 错误，不得动账号 2 的文字待核副本。
    f.emit(
        1,
        "commandFailed",
        json!({"kind":"sendRawMessage","roomId":-7,"message":"模拟敏感底层错误"}),
    );
    assert_eq!(f.chat.status, "账号 1 · 原始消息发送失败，请核实聊天记录");
    {
        let pending = &f
            .chat
            .bridge
            .as_ref()
            .unwrap()
            .sessions
            .get(&2)
            .unwrap()
            .rooms
            .get(&-7)
            .unwrap()
            .pending;
        assert_eq!(pending.unconfirmed(), 1);
    }
    assert!(f.chat.room().draft.is_empty());

    // 来源账号上的精确回执仍可结算该副本并回填文字草稿。
    f.emit(
        2,
        "commandFailed",
        json!({"kind":"sendRawMessage","roomId":-7,"receipt":receipt}),
    );
    assert_eq!(f.chat.room().draft.text, marker);
    assert_eq!(
        f.chat
            .bridge
            .as_ref()
            .unwrap()
            .sessions
            .get(&2)
            .unwrap()
            .rooms
            .get(&-7)
            .unwrap()
            .pending
            .unconfirmed(),
        0
    );
}
