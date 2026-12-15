//! 本地历史库：账号隔离、离线只读、分页游标与只读守卫。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

use crate::App;
use crate::app::storage;
use crate::app::storage::db;
use crate::bridge::Bridge;
use crate::ica::BridgeEvent;
use crate::model::{Chat, Message};

fn temp_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ica-native-storage-{}-{}-{tag}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn inject(app: &mut App, account: usize, name: &str, data: Value) {
    app.chat
        .bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    cpui::doctest::update(|control| cpui::App::update(app, control));
}

fn listed(room: i64, name: &str, utime: i64) -> Value {
    json!([[{
        "roomId": room,
        "roomName": name,
        "priority": 3,
        "index": 0,
        "utime": utime,
        "unreadCount": 0,
        "lastMessage": {
            "content": "上一条",
            "timestamp": "09:30",
            "username": "甲",
            "userId": 1001
        }
    }]])
}

fn posted(id: &str, sender: i64, name: &str, text: &str, time: i64) -> Value {
    json!({
        "_id": id,
        "username": name,
        "senderId": sender,
        "content": text,
        "time": time
    })
}

#[test]
fn migrated_history_database_copies_sidecars_and_opens_offline() {
    use ica_config::migration::migrate_with;
    use ica_config::paths::{MapEnv, Platform, resolve};

    let base = temp_dir("migration");
    let local = base.join("local");
    let legacy_db_dir = local.join("ica-cpui").join("data").join("databases");
    std::fs::create_dir_all(&legacy_db_dir).unwrap();
    let valid_source = legacy_db_dir.join("10001.db");
    {
        let connection = db::open_writer(&valid_source).unwrap();
        drop(connection);
    }
    std::fs::write(legacy_db_dir.join("10002.db"), b"not-opened-dummy").unwrap();
    std::fs::write(legacy_db_dir.join("10002.db-wal"), b"wal-sidecar").unwrap();
    std::fs::write(legacy_db_dir.join("10002.db-shm"), b"shm-sidecar").unwrap();
    std::fs::write(legacy_db_dir.join("10002.db-journal"), b"journal-sidecar").unwrap();
    let env =
        MapEnv::new(base.join("temp")).with("LOCALAPPDATA", local.to_string_lossy().into_owned());
    let paths = resolve(&env, Platform::Windows);

    let report = migrate_with(&env, Platform::Windows, None);
    assert!(report.is_clean(), "{report:?}");
    let new_db_dir = paths.data_dir().unwrap().join("databases");
    assert_eq!(
        std::fs::read(new_db_dir.join("10002.db")).unwrap(),
        b"not-opened-dummy"
    );
    assert_eq!(
        std::fs::read(new_db_dir.join("10002.db-wal")).unwrap(),
        b"wal-sidecar"
    );
    assert_eq!(
        std::fs::read(new_db_dir.join("10002.db-shm")).unwrap(),
        b"shm-sidecar"
    );
    assert_eq!(
        std::fs::read(new_db_dir.join("10002.db-journal")).unwrap(),
        b"journal-sidecar"
    );
    assert!(valid_source.is_file(), "旧库源文件保持不动");

    let migrated = new_db_dir.join("10001.db");
    let chat = storage::open_offline(migrated.to_str().unwrap()).unwrap();
    assert!(chat.storage.local.is_some());
    assert!(chat.rooms.is_empty());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn bridge_events_mirror_per_account_and_open_read_only_without_leaks() {
    let dir = temp_dir("mirror");
    let (bridge, _commands) = Bridge::simulated(2);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    storage::enable_at(&mut app.chat, dir.clone());
    for (account, uin, name) in [(1, 101_i64, "[1] 甲群"), (2, 202_i64, "乙群")] {
        inject(
            &mut app,
            account,
            "onlineData",
            json!([{"uin": uin, "online": true}]),
        );
        inject(
            &mut app,
            account,
            "setAllRooms",
            listed(-7, name, 1_700_000_000_000),
        );
    }
    assert!(dir.join("databases").join("101.db").is_file());
    assert!(dir.join("databases").join("202.db").is_file());

    let room = -7_i64;
    inject(
        &mut app,
        1,
        "addMessage",
        json!([{"roomId": room, "message": posted("m1", 1001, "甲", "你好", 1_700_000_001_000)}]),
    );
    inject(
        &mut app,
        1,
        "addMessage",
        json!([{"roomId": room, "message": posted("m2", 1002, "乙", "在吗", 1_700_000_002_000)}]),
    );
    inject(
        &mut app,
        1,
        "addMessage",
        json!([{"roomId": room, "message": posted("m3", 101, "我", "我在", 1_700_000_003_000)}]),
    );
    // 同一个协议房间号在另一个账号下：必须写进另一个文件。
    inject(
        &mut app,
        2,
        "addMessage",
        json!([{"roomId": room, "message": posted("n1", 2001, "丙", "只属于账号二", 1_700_000_004_000)}]),
    );
    inject(
        &mut app,
        1,
        "renewMessage",
        json!({"roomId": room, "messageId": "m1", "message": {"content": "你好（已编辑）"}}),
    );
    inject(&mut app, 1, "deleteMessage", json!("m2"));

    let mine_path = dir.join("databases").join("101.db");
    let chat = storage::open_offline(mine_path.to_str().unwrap()).unwrap();
    assert_eq!(chat.account_uid(0), Some(101));
    assert_eq!(chat.rooms.len(), 1);
    let room = &chat.rooms[0];
    assert_eq!(
        (room.remote_id, room.name.as_str()),
        (-7, "[1] 甲群"),
        "真实房间名里的方括号前缀不能被当成内部账号序号剥掉"
    );
    assert_eq!(room.activity_ms, 1_700_000_003_000);
    let texts: Vec<&str> = room.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["你好（已编辑）", "消息已撤回", "我在"]);
    assert!(room.messages[2].mine && !room.messages[0].mine);
    assert!(room.messages.iter().all(|m| m.text != "只属于账号二"));

    let other_path = dir.join("databases").join("202.db");
    let other = storage::open_offline(other_path.to_str().unwrap()).unwrap();
    let texts: Vec<&str> = other.rooms[0]
        .messages
        .iter()
        .map(|m| m.text.as_str())
        .collect();
    assert_eq!(texts, ["只属于账号二"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_only_history_pages_older_messages_and_refuses_writes() {
    let dir = temp_dir("pages");
    let (bridge, _commands) = Bridge::simulated(1);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    storage::enable_at(&mut app.chat, dir.clone());
    inject(
        &mut app,
        1,
        "onlineData",
        json!([{"uin": 101, "online": true}]),
    );
    inject(
        &mut app,
        1,
        "setAllRooms",
        listed(-7, "甲群", 1_700_000_000_000),
    );
    let total = crate::app::storage::history::PAGE + 5;
    let messages: Vec<Value> = (0..total)
        .map(|i| {
            let mut message = posted(
                &format!("m{i}"),
                1001,
                "甲",
                &format!("第 {i} 条"),
                1_700_000_000_000 + i as i64,
            );
            message["files"] = json!([]);
            message
        })
        .collect();
    inject(
        &mut app,
        1,
        "setMessages",
        json!([{"roomId": -7, "messages": messages}]),
    );
    let path = dir.join("databases").join("101.db");
    let before = std::fs::metadata(&path).unwrap().len();
    let mut chat = storage::open_offline(path.to_str().unwrap()).unwrap();
    let room = &chat.rooms[0];
    assert_eq!(room.messages.len(), crate::app::storage::history::PAGE);
    assert_eq!(
        room.messages[0].text,
        format!("第 {} 条", total - crate::app::storage::history::PAGE)
    );
    assert_eq!(
        room.messages.last().unwrap().text,
        format!("第 {} 条", total - 1)
    );
    assert!(room.has_older);
    chat.fetch(0, true);
    let room = &chat.rooms[0];
    assert_eq!(room.messages.len(), total);
    assert_eq!(room.messages[0].text, "第 0 条");
    assert!(!room.has_older);

    // 只读会话：本地假发送与模拟来信都被拒绝，库文件也不被改动。
    let count = chat.rooms[0].messages.len();
    assert!(!chat.send_at(
        0,
        Message {
            text: "不该发出去".into(),
            ..Default::default()
        }
    ));
    assert!(chat.status.contains("只读"));
    chat.simulate();
    assert_eq!(chat.rooms[0].messages.len(), count);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), before);
    let conn = db::open_reader(&path).unwrap();
    assert!(conn.execute("DELETE FROM messages", []).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_or_foreign_history_files_report_readable_reasons_without_side_effects() {
    let dir = temp_dir("broken");
    let missing = dir.join("databases").join("999999.db");
    let error = storage::open_offline(missing.to_str().unwrap())
        .err()
        .expect("应当失败");
    assert!(error.contains("不存在"), "unexpected error: {error}");
    assert!(!missing.exists(), "打不开时不能创建空库");

    // 一个只有别家表的 SQLite 文件：不能当成历史库打开。
    let foreign = dir.join("foreign.db");
    let conn = rusqlite::Connection::open(&foreign).unwrap();
    conn.execute_batch("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT); INSERT INTO notes VALUES (1, 'x');")
        .unwrap();
    drop(conn);
    let error = storage::open_offline(foreign.to_str().unwrap())
        .err()
        .expect("应当失败");
    assert!(error.contains("rooms"), "unexpected error: {error}");
    // 非法目标名直接报可读原因。
    let error = storage::open_offline("not-a-uin").err().expect("应当失败");
    assert!(error.contains("无法识别"), "unexpected error: {error}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 只读打开并把每个会话的首屏都取出来：只读界面本来也只在选中会话时取首屏。
fn offline_at(dir: &std::path::Path, uin: i64) -> Chat {
    let path = dir.join("databases").join(format!("{uin}.db"));
    let mut chat = storage::open_offline(path.to_str().unwrap()).unwrap();
    for index in 0..chat.rooms.len() {
        chat.fetch(index, false);
    }
    chat
}

fn texts_of(chat: &Chat, remote: i64) -> Vec<String> {
    chat.rooms
        .iter()
        .find(|room| room.remote_id == remote)
        .map_or_else(Vec::new, |room| {
            room.messages.iter().map(|m| m.text.clone()).collect()
        })
}

#[test]
fn remove_messages_ack_only_tombstones_confirmed_ids_and_ignores_stale_replies() {
    let dir = temp_dir("ack");
    let (bridge, _commands) = Bridge::simulated(1);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    storage::enable_at(&mut app.chat, dir.clone());
    inject(
        &mut app,
        1,
        "onlineData",
        json!([{"uin": 101, "online": true}]),
    );
    inject(
        &mut app,
        1,
        "setAllRooms",
        json!([[
            {"roomId":-7,"roomName":"甲群","priority":3,"index":0,"utime":2_000,"unreadCount":0,"lastMessage":{}},
            {"roomId":-8,"roomName":"乙群","priority":3,"index":0,"utime":2_000,"unreadCount":0,"lastMessage":{}}
        ]]),
    );
    for (room, id, text) in [(-7_i64, "m7", "七"), (-8, "m8", "八")] {
        inject(
            &mut app,
            1,
            "addMessage",
            json!([{"roomId": room, "message": posted(id, 1001, "甲", text, 1_700_000_001_000)}]),
        );
    }
    let set_pending = |app: &mut App, remote: i64, ids: &[&str]| {
        let generation = app
            .chat
            .bridge
            .as_ref()
            .map_or(0, |bridge| bridge.generation(1));
        let room = app
            .chat
            .rooms
            .iter_mut()
            .find(|room| room.remote_id == remote && room.account == 1)
            .unwrap();
        let local_room_id = room.id;
        room.selection.extra.pending_deletes.insert(
            remote,
            crate::chat::message_ops::events::PendingDelete {
                request_id: None,
                local_room_id,
                remote_room: remote,
                message_ids: ids.iter().map(|id| (*id).to_owned()).collect(),
                generation,
            },
        );
    };
    let ack = |app: &mut App, ack: Value| {
        inject(
            app,
            1,
            "socketApiResponse",
            json!({"event": "removeMessages", "ack": [ack]}),
        );
    };

    // 两个房间都被塞成“在途”（模拟旧状态/异常并发）：回执只确认了 m7，绝不能顺带删掉 m8。
    set_pending(&mut app, -7, &["m7"]);
    set_pending(&mut app, -8, &["m8"]);
    ack(&mut app, json!({"ok": true, "removedIds": ["m7"]}));
    assert_eq!(texts_of(&app.chat, -7), Vec::<String>::new());
    assert_eq!(texts_of(&app.chat, -8), ["八"]);
    {
        let chat = offline_at(&dir, 101);
        assert!(texts_of(&chat, -7).is_empty());
        assert_eq!(texts_of(&chat, -8), ["八"], "未确认的房间不能被镜像墓碑");
    }
    // 缺失 ok：即使带了 removedIds 也不算成功，本地与镜像都不动，且请求不会卡在待确认里。
    for (remote, id, text) in [(-7_i64, "a", "甲"), (-8, "b", "乙")] {
        inject(
            &mut app,
            1,
            "addMessage",
            json!([{"roomId": remote, "message": posted(id, 1001, "甲", text, 1_700_000_002_000)}]),
        );
    }
    set_pending(&mut app, -7, &["a"]);
    ack(&mut app, json!({"removedIds": ["a"]}));
    assert_eq!(texts_of(&app.chat, -7), ["甲"]);
    assert!(
        app.chat
            .rooms
            .iter()
            .all(|room| room.selection.extra.pending_deletes.is_empty())
    );
    assert!(
        app.chat.status.contains("删除消息失败"),
        "{}",
        app.chat.status
    );
    // ok: true 但没有 removedIds：没有任何确认的 ID，不动本地记录。
    set_pending(&mut app, -8, &["b"]);
    ack(&mut app, json!({"ok": true}));
    assert_eq!(texts_of(&app.chat, -8), ["八", "乙"]);
    {
        let chat = offline_at(&dir, 101);
        assert_eq!(texts_of(&chat, -7), ["甲"]);
        assert_eq!(texts_of(&chat, -8), ["八", "乙"]);
    }
    // ok: true 的 removedIds 里混进不属于本次请求的 ID：只删与请求交集内的那条。
    inject(
        &mut app,
        1,
        "addMessage",
        json!([{"roomId": -7, "message": posted("x", 1001, "甲", "没请求删的", 1_700_000_002_500)}]),
    );
    set_pending(&mut app, -7, &["x2"]);
    inject(
        &mut app,
        1,
        "addMessage",
        json!([{"roomId": -7, "message": posted("x2", 1001, "甲", "请求删的", 1_700_000_002_600)}]),
    );
    ack(&mut app, json!({"ok": true, "removedIds": ["x2", "x"]}));
    assert_eq!(texts_of(&app.chat, -7), ["甲", "没请求删的"]);
    // 成功回执只删 confirmed；重复/迟到的回执没有在途请求可对应，不再动后来新增的消息。
    inject(
        &mut app,
        1,
        "addMessage",
        json!([{"roomId": -7, "message": posted("c", 1001, "甲", "后来的", 1_700_000_003_000)}]),
    );
    set_pending(&mut app, -8, &["b"]);
    ack(&mut app, json!({"ok": true, "removedIds": ["b"]}));
    assert_eq!(texts_of(&app.chat, -8), ["八"]);
    let settled = app.chat.status.clone();
    ack(&mut app, json!({"ok": true, "removedIds": ["b"]}));
    assert_eq!(app.chat.status, settled, "迟到回执不应改写状态");
    assert_eq!(texts_of(&app.chat, -7), ["甲", "没请求删的", "后来的"]);

    // 跨端广播 removeMessages：镜像按事件移除并留墓碑，旧历史页不能再把它写回来。
    inject(
        &mut app,
        1,
        "removeMessages",
        json!({"roomId": -7, "messageIds": ["c"]}),
    );
    inject(
        &mut app,
        1,
        "setMessages",
        json!([{"roomId": -7, "messages": [posted("c", 1001, "甲", "后来的", 1_700_000_003_000)]}]),
    );
    {
        assert_eq!(texts_of(&app.chat, -7), ["甲", "没请求删的"]);
        let chat = offline_at(&dir, 101);
        assert_eq!(texts_of(&chat, -7), ["甲", "没请求删的"]);
        assert_eq!(texts_of(&chat, -8), ["八"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stale_pages_never_revive_retracted_hidden_or_deleted_messages() {
    let dir = temp_dir("tombstone");
    let (bridge, _commands) = Bridge::simulated(1);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    storage::enable_at(&mut app.chat, dir.clone());
    inject(
        &mut app,
        1,
        "onlineData",
        json!([{"uin": 101, "online": true}]),
    );
    inject(
        &mut app,
        1,
        "setAllRooms",
        listed(-7, "甲群", 1_700_000_000_000),
    );
    let page = |ids: &[(&str, &str, i64, bool)]| -> Value {
        let messages: Vec<Value> = ids
            .iter()
            .map(|(id, text, time, deleted)| {
                let mut message = posted(id, 1001, "甲", text, *time);
                message["deleted"] = json!(deleted);
                message
            })
            .collect();
        json!([{"roomId": -7, "messages": messages}])
    };
    let original = page(&[
        ("m1", "原文一", 1_700_000_001_000, false),
        ("m2", "原文二", 1_700_000_002_000, false),
        ("m3", "原文三", 1_700_000_003_000, false),
    ]);
    inject(&mut app, 1, "setMessages", original.clone());
    inject(&mut app, 1, "deleteMessage", json!("m1"));
    inject(
        &mut app,
        1,
        "hideMessage",
        json!({"roomId": -7, "messageId": "m2"}),
    );
    inject(
        &mut app,
        1,
        "removeMessages",
        json!({"roomId": -7, "messageIds": ["m3"]}),
    );
    // 撤回先于正文到达（m9 还没入库），随后旧历史页又把三者的 deleted=false 原文整页送来。
    inject(&mut app, 1, "deleteMessage", json!("m9"));
    let mut late = original;
    late[0]["messages"].as_array_mut().unwrap().push(posted(
        "m9",
        1001,
        "甲",
        "迟到的原文",
        1_700_000_009_000,
    ));
    inject(&mut app, 1, "setMessages", late);
    let chat = offline_at(&dir, 101);
    assert_eq!(
        texts_of(&chat, -7),
        ["消息已撤回", "消息已隐藏", "消息已撤回"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renew_message_patch_merges_fields_and_tombstones_early_recall_with_reason() {
    let dir = temp_dir("renew-patch");
    let (bridge, _commands) = Bridge::simulated(1);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    storage::enable_at(&mut app.chat, dir.clone());
    inject(
        &mut app,
        1,
        "onlineData",
        json!([{"uin": 101, "online": true}]),
    );
    inject(
        &mut app,
        1,
        "setAllRooms",
        listed(-7, "甲群", 1_700_000_000_000),
    );
    let mut original = posted("m1", 1001, "甲", "旧正文", 1_700_000_001_000);
    original["replyMessage"] = json!({"_id": "q1", "content": "旧引用", "username": "乙"});
    original["files"] =
        json!([{"type": "file", "url": "https://example.invalid/old", "name": "old.txt"}]);
    inject(
        &mut app,
        1,
        "addMessage",
        json!([{"roomId": -7, "message": original}]),
    );
    inject(
        &mut app,
        1,
        "renewMessage",
        json!({
            "roomId": -7,
            "messageId": "m1",
            "message": {
                "content": "新正文",
                "files": [{"type": "file", "url": "https://example.invalid/new", "name": "new.txt"}],
                "replyMessage": {"_id": "q2", "content": "新引用", "username": "乙"}
            }
        }),
    );
    let ui_message = || {
        app.chat
            .rooms
            .iter()
            .find(|room| room.remote_id == -7)
            .and_then(|room| {
                room.messages
                    .iter()
                    .find(|message| message.remote_id == "m1")
            })
            .cloned()
            .expect("m1 已加载")
    };
    let updated = ui_message();
    assert_eq!(updated.text, "新正文");
    assert_eq!(updated.file.as_deref(), Some("new.txt"));
    assert!(
        updated
            .downloads
            .iter()
            .any(|file| file.name.as_deref() == Some("new.txt"))
    );
    assert!(
        updated
            .quote
            .as_deref()
            .is_some_and(|quote| quote.contains("新引用"))
    );
    assert_eq!(updated.quote_id.as_deref(), Some("q2"));

    // 撤回补丁先于消息正文到达：墓碑保留 recallInfo，迟到历史页不能复活原文。
    inject(
        &mut app,
        1,
        "renewMessage",
        json!({
            "roomId": -7,
            "messageId": "late",
            "message": {
                "deleted": true,
                "reveal": false,
                "recallInfo": "{\"time\":123,\"operator_id\":\"管理员(9)\"}"
            }
        }),
    );
    let mut late = posted("late", 1002, "乙", "迟到原文", 1_700_000_002_000);
    late["files"] = json!([
        {"type":"image/png", "url":"data:image/png;base64,AQID", "order":2, "isFace":true},
        {"type":"file", "name":"资料.txt"}
    ]);
    late["replyMessage"] = json!({"_id":"q3", "content":"旧引用", "username":"甲"});
    late["markdown"] = json!(true);
    late["button_rows"] = json!([[{"label":"查看"}]]);
    late["emoji_reactions"] = json!([{"id":"1", "count":2}]);
    inject(
        &mut app,
        1,
        "setMessages",
        json!([{"roomId": -7, "messages": [late]}]),
    );
    let late_ui = app
        .chat
        .rooms
        .iter()
        .find(|room| room.remote_id == -7)
        .and_then(|room| {
            room.messages
                .iter()
                .find(|message| message.remote_id == "late")
        })
        .cloned()
        .expect("迟到消息已加载");
    assert!(late_ui.recalled() && late_ui.can_reveal_recall());
    assert!(late_ui.images[0].sticker && late_ui.images[0].bytes.is_some());
    assert_eq!(late_ui.text, "消息已撤回");
    let info = late_ui.recall_info.expect("撤回说明应来自补丁");
    assert_eq!(info.time, Some(123));
    assert_eq!(info.operator, "管理员(9)");

    inject(
        &mut app,
        1,
        "revealMessage",
        json!({"roomId": -7, "messageId": "late"}),
    );
    let shown = app
        .chat
        .room()
        .messages
        .iter()
        .find(|m| m.remote_id == "late")
        .unwrap();
    assert!(!shown.system && shown.visibility.deleted);
    assert_eq!(shown.text, "迟到原文");
    assert_eq!(shown.quote_id.as_deref(), Some("q3"));
    assert_eq!(shown.file.as_deref(), Some("资料.txt"));
    inject(
        &mut app,
        1,
        "renewMessage",
        json!({"roomId": -7,"messageId":"late","message":{"reveal":false}}),
    );
    assert!(
        app.chat
            .room()
            .messages
            .iter()
            .any(|m| m.remote_id == "late" && m.recalled())
    );

    let offline = offline_at(&dir, 101);
    let room = offline
        .rooms
        .iter()
        .find(|room| room.remote_id == -7)
        .expect("离线库包含会话");
    let late = room
        .messages
        .iter()
        .find(|message| message.remote_id == "late")
        .expect("迟到消息已入库");
    assert_eq!(late.text, "消息已撤回");
    assert!(late.images[0].sticker && late.markdown && !late.button_rows.is_empty());
    assert_eq!(late.reactions[0].count, 2);
    assert_eq!(late.reply_files[0].order, Some(2));
    assert_eq!(
        late.recall_info
            .as_ref()
            .map(|info| (info.time, info.operator.as_str())),
        Some((Some(123), "管理员(9)"))
    );
    let patched = room
        .messages
        .iter()
        .find(|message| message.remote_id == "m1")
        .expect("m1 已入库");
    assert_eq!(patched.text, "新正文");
    assert_eq!(patched.file.as_deref(), Some("new.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quotes_to_deleted_or_only_retracted_messages_are_redacted_even_when_not_loaded() {
    let dir = temp_dir("quotes");
    let path = dir.join("quotes.db");
    let conn = db::open_writer(&path).unwrap();
    let room = -7_i64;
    db::upsert_room(
        &conn,
        &db::RoomRow {
            room_id: "-7".into(),
            name: "群".into(),
            priority: 3,
            utime: 5_000,
            ..Default::default()
        },
    )
    .unwrap();
    // q1 从未入库，只留下撤回墓碑；q2 入库后被删除；q3 入库后被隐藏。
    db::mark_message(&conn, None, "q1", db::MessageMark::Deleted).unwrap();
    db::upsert_message(
        &conn,
        room,
        &posted("q2", 1001, "甲", "被删除的原文", 1_500),
    )
    .unwrap();
    db::remove_messages_in_room(&conn, None, &["q2".to_owned()]).unwrap();
    db::upsert_message(
        &conn,
        room,
        &posted("q3", 1001, "甲", "被隐藏的原文", 1_600),
    )
    .unwrap();
    db::mark_message(&conn, None, "q3", db::MessageMark::Hidden).unwrap();
    let quote = |id: &str, text: &str| json!({"_id": id, "content": text, "username": "甲"});
    for (id, text, time, quoted, secret) in [
        ("r1", "回复一", 2_000, "q1", "机密原文一"),
        ("r2", "回复二", 2_100, "q2", "机密原文二"),
        ("r3", "回复三", 2_200, "q3", "机密原文三"),
    ] {
        let mut message = posted(id, 1002, "乙", text, time);
        message["replyMessage"] = quote(quoted, secret);
        db::upsert_message(&conn, room, &message).unwrap();
    }
    drop(conn);
    let chat = storage::open_offline(path.to_str().unwrap()).unwrap();
    let loaded = &chat.rooms[0];
    let replies: Vec<_> = loaded
        .messages
        .iter()
        .filter(|message| message.remote_id.starts_with('r'))
        .collect();
    assert_eq!(replies.len(), 3);
    assert!(
        loaded
            .messages
            .iter()
            .any(|message| message.remote_id == "q3" && message.text == "消息已隐藏"),
        "被隐藏的原消息自己也要遮蔽"
    );
    for message in replies {
        assert!(
            message.quote.is_none() && message.quote_id.is_none(),
            "被保护消息的引用原文不能出现在只读历史里：{:?}",
            message.quote
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn paging_advances_by_raw_sql_rows_when_a_row_cannot_be_read() {
    let dir = temp_dir("skip");
    let path = dir.join("skip.db");
    let conn = db::open_writer(&path).unwrap();
    let room = -7_i64;
    db::upsert_room(
        &conn,
        &db::RoomRow {
            room_id: "-7".into(),
            name: "群".into(),
            priority: 3,
            utime: 500,
            ..Default::default()
        },
    )
    .unwrap();
    for i in 1..=45_i64 {
        let message = posted(&format!("m{i}"), 1001, "甲", &format!("消息{i}"), i * 10);
        db::upsert_message(&conn, room, &message).unwrap();
    }
    // 一条 _id 为空、无法还原成报文的坏行夹在第一页里。
    conn.execute(
        "INSERT INTO messages (_id, username, content, time, roomId) VALUES ('', '坏', '坏行', 105, ?1)",
        rusqlite::params![room],
    )
    .unwrap();
    drop(conn);
    let mut chat = storage::open_offline(path.to_str().unwrap()).unwrap();
    assert_eq!(
        chat.rooms[0].messages.len(),
        crate::app::storage::history::PAGE - 1,
        "坏行不显示"
    );
    assert!(chat.rooms[0].has_older, "坏行不能让更早的历史被提前截断");
    chat.fetch(0, true);
    let texts: Vec<&str> = chat.rooms[0]
        .messages
        .iter()
        .map(|m| m.text.as_str())
        .collect();
    assert_eq!(texts.len(), 45);
    assert_eq!(texts.first().copied(), Some("消息1"));
    assert_eq!(texts.last().copied(), Some("消息45"));
    assert!(!chat.rooms[0].has_older);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn room_deltas_preserve_wire_columns_and_do_not_rewrite_other_rows_or_unready_groups() {
    let dir = temp_dir("deltas");
    let path = storage::database_path(&dir, 101);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE rooms(roomId TEXT PRIMARY KEY,roomName TEXT);
        CREATE TABLE messages(_id TEXT PRIMARY KEY,roomId INTEGER,time INTEGER);
        CREATE TABLE chatGroups(name TEXT PRIMARY KEY,rooms TEXT);
        INSERT INTO chatGroups VALUES ('旧分组','[-8]');",
    )
    .unwrap();
    let (bridge, _commands) = Bridge::simulated(1);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    storage::enable_at(&mut app.chat, dir.clone());
    let mut first = listed(-7, "群", 100)[0][0].clone();
    first["index"] = json!(17);
    first["users"] = json!([{"_id":1,"username":"甲"}]);
    first["unreadCount"] = json!(3);
    first["at"] = json!(true);
    first["atMessageId"] = json!("m1");
    inject(
        &mut app,
        1,
        "setAllRooms",
        json!([[first, listed(-8, "另一群", 50)[0][0]]]),
    );
    assert!(db::load_rooms(&db).unwrap().is_empty());
    inject(
        &mut app,
        1,
        "onlineData",
        json!([{"uin":101,"online":true}]),
    );
    let rows = db::load_rooms(&db).unwrap();
    assert_eq!(rows.len(), 2, "{}", app.chat.status);
    assert_eq!(rows[0].index, 17);
    assert_eq!(rows[0].users, Some(first["users"].to_string()));
    assert_eq!(rows[0].at_message_id.as_deref(), Some("m1"));
    assert_eq!(db::load_groups(&db).unwrap()[0].name, "旧分组");
    db.execute_batch("CREATE TRIGGER no_full_write BEFORE INSERT ON rooms WHEN NEW.roomId='-8' BEGIN SELECT RAISE(ABORT,'unexpected rewrite'); END;").unwrap();
    first["notifyMode"] = json!(4);
    first["priority"] = json!(1);
    inject(&mut app, 1, "updateRoom", json!([first, false]));
    let row = &db::load_rooms(&db).unwrap()[0];
    assert_eq!((row.notify_mode, row.unread), (Some(4), 3));
    assert!(app.chat.room().suppress_auto_read);
    crate::chat::shell::mark_read(&mut app.chat, 0).unwrap();
    storage::sync(&mut app.chat);
    let row = &db::load_rooms(&db).unwrap()[0];
    assert_eq!((row.unread, row.at_message_id.as_ref()), (0, None));
    first["unreadCount"] = json!(2);
    first["at"] = json!(false);
    first["atMessageId"] = Value::Null;
    inject(&mut app, 1, "updateRoom", json!([first, false]));
    assert_eq!(app.chat.room().unread, 2, "另一端主动标未读应越过旧水位");
    assert_eq!(db::load_rooms(&db).unwrap()[0].unread, 2);
    inject(
        &mut app,
        1,
        "setAllChatGroups",
        json!([[{"name":"服务端","index":7,"rooms":[-7]}]]),
    );
    let groups = db::load_groups(&db).unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!((&*groups[0].name, groups[0].index), ("服务端", 7));
    inject(&mut app, 1, "setAllChatGroups", json!([[{"rooms":[]}]]));
    assert_eq!(db::load_groups(&db).unwrap(), groups);
    inject(&mut app, 1, "setAllChatGroups", json!([[]]));
    assert!(db::load_groups(&db).unwrap().is_empty());
    drop((app, db));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn contact_history_and_same_frame_renewal_keep_online_and_offline_in_order() {
    let dir = temp_dir("contact");
    let (bridge, _commands) = Bridge::simulated(1);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    storage::enable_at(&mut app.chat, dir.clone());
    inject(
        &mut app,
        1,
        "onlineData",
        json!([{"uin":101,"online":true}]),
    );
    app.chat.open_room(1, 42, "联系人".into()).unwrap();
    let first = posted("x", 42, "甲", "初始", 1_700_000_000_000);
    inject(
        &mut app,
        1,
        "setMessages",
        json!([{"roomId":42,"messages":[first]}]),
    );
    assert_eq!(texts_of(&offline_at(&dir, 101), 42), ["初始"]);
    let b = app.chat.bridge.as_ref().unwrap();
    b.inject(BridgeEvent::from_protocol(
        "1",
        "renewMessage",
        json!({"roomId":42,"messageId":"x","message":{"content":"旧补丁"}}),
    ));
    let latest = posted("x", 42, "甲", "新回显", 1_700_000_000_000);
    inject(
        &mut app,
        1,
        "addMessage",
        json!([{"roomId":42,"message":latest}]),
    );
    assert_eq!(texts_of(&app.chat, 42), ["新回显"]);
    assert_eq!(texts_of(&offline_at(&dir, 101), 42), ["新回显"]);
    drop(app);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scoped_markers_survive_old_page_and_do_not_cross_rooms() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE cpuiRedactions(_id TEXT PRIMARY KEY,deleted INTEGER,hide INTEGER,reveal INTEGER,flash INTEGER); INSERT INTO cpuiRedactions VALUES ('a',1,NULL,0,NULL);").unwrap();
    db::create_schema(&conn).unwrap();
    db::remove_messages_in_room(&conn, Some(-8), &["a".to_owned()]).unwrap();
    let msg = posted("a", 42, "甲", "原文", 1_700_000_000_000);
    db::upsert_message(&conn, -7, &msg).unwrap();
    let page = || {
        db::load_messages(&conn, -7, None, 1)
            .unwrap()
            .messages
            .pop()
            .unwrap()
    };
    assert_eq!(page()["deleted"], true, "旧表无作用域墓碑仍有效");
    db::mark_message(&conn, Some(-7), "a", db::MessageMark::Revealed).unwrap();
    let mut hidden = msg;
    hidden["hide"] = json!(1);
    db::upsert_message(&conn, -7, &hidden).unwrap();
    assert_eq!(page()["reveal"], false, "新隐藏不能继承旧显示决定");
    let patch =
        crate::bridge::patch::MessagePatch::parse(&json!({"reveal":1,"content":"错误会话"}))
            .unwrap();
    db::apply_message_patch(&conn, Some(-8), "a", &patch).unwrap();
    assert_eq!(page()["content"], "原文");
    let patch = crate::bridge::patch::MessagePatch::parse(&json!({"hide":0,"deleted":0})).unwrap();
    db::apply_message_patch(&conn, Some(-7), "a", &patch).unwrap();
    assert_eq!(
        (page()["hide"].as_bool(), page()["deleted"].as_bool()),
        (Some(true), Some(true))
    );
}

#[test]
fn versioned_legacy_database_remains_upgradable_by_electron() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE dbVersion(dbVersion INTEGER); INSERT INTO dbVersion VALUES(14);CREATE TABLE messages(_id TEXT PRIMARY KEY);").unwrap();
    assert!(db::create_schema(&conn).is_err());
    // 原版 v14 -> v15 无条件补列，不能由镜像抢先创建。
    conn.execute("ALTER TABLE messages ADD COLUMN recallInfo TEXT", [])
        .unwrap();
    assert!(!db::table_exists(&conn, "cpuiRemoved").unwrap());
}

#[test]
fn disconnect_during_protected_reveal_preserves_hidden_history() {
    use cpui_test::{Harness, Role, Setup};
    let dir = temp_dir("visibility");
    let (bridge, mut commands) = Bridge::simulated(1);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    storage::enable_at(&mut app.chat, dir.clone());
    inject(
        &mut app,
        1,
        "onlineData",
        json!([{"uin":101,"online":true}]),
    );
    inject(&mut app, 1, "setAllRooms", listed(-7, "测试", 100));
    let mut msg = posted("hide", 42, "甲", "合成测试消息", 1_700_000_000_000);
    msg["hide"] = json!(1);
    msg["reveal"] = json!(0);
    inject(
        &mut app,
        1,
        "setMessages",
        json!([{"roomId":-7,"messages":[msg]}]),
    );
    let mut h = Harness::with(Setup::new().size(1000, 700), app);
    h.click(Role::Button, "恢复显示");
    inject(
        &mut h.app,
        1,
        "messageVisibilityResult",
        json!({"kind":"revealMessage","roomId":-7,"messageId":"hide","sent":true}),
    );
    assert!(std::iter::from_fn(||commands[0].try_recv().ok()).any(|cmd|matches!(cmd,crate::ica::IcaCommand::SocketApiCallTracked{event,..} if event=="fetchMessagesAround")));
    inject(&mut h.app, 1, "socketDisconnected", Value::Null);
    assert!(h.app.chat.room().messages[0].hidden);
    assert_eq!(texts_of(&offline_at(&dir, 101), -7), ["消息已隐藏"]);
    drop(h);
    std::fs::remove_dir_all(dir).unwrap();
}
