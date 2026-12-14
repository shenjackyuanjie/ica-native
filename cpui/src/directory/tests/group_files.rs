//! 群文件状态与写操作分支：面包屑、名称校验、群与私聊的下发通道、账号离线不回退。

use crate::App;
use crate::bridge::Bridge;
use crate::directory::{Key, files};
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::Chat;
use serde_json::{Value, json};

fn inject(app: &mut App, account: usize, name: &str, data: Value) {
    app.chat
        .bridge
        .as_ref()
        .unwrap()
        .inject(BridgeEvent::from_protocol(account.to_string(), name, data));
    cpui::doctest::update(|control| cpui::App::update(app, control));
}

fn rooms() -> Value {
    json!([[
        {"roomId":-7,"roomName":"示例群","priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}},
        {"roomId":88,"roomName":"好友","priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}}
    ]])
}

/// 一个群聊和一个好友会话，供群文件通道的账号与房间判定使用。
fn connected() -> (App, tokio::sync::mpsc::UnboundedReceiver<IcaCommand>) {
    let (bridge, mut commands) = Bridge::simulated(1);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    inject(
        &mut app,
        1,
        "onlineData",
        json!([{"uin": 10001, "online": true}]),
    );
    inject(&mut app, 1, "setAllRooms", rooms());
    while commands[0].try_recv().is_ok() {}
    (app, commands.remove(0))
}

#[test]
fn group_file_breadcrumb_follows_entered_folders_and_stops_at_root() {
    let mut st = files::GroupFilesState::default();
    assert_eq!(st.folder_name(), "根目录");
    assert_eq!(files::dir_arg(&st.folder_fid), "/");
    assert!(!st.up(), "根目录没有上一级");
    assert!(st.enter("dir-a", "资料"));
    assert!(st.enter("dir-b", " 照片 "));
    assert_eq!(files::dir_arg(&st.folder_fid), "dir-b");
    assert_eq!(
        st.crumbs()
            .into_iter()
            .map(|(_, name)| name)
            .collect::<Vec<_>>(),
        ["根目录", "资料", "照片"]
    );
    // 同一个目录不重复入栈；空 fid 或空名同样不写面包屑。
    assert!(!st.enter("dir-b", "照片"));
    assert!(!st.enter("", "空"));
    assert!(!st.enter("dir-c", "   "));
    assert_eq!(st.folder_stack.len(), 2);
    // 点面包屑回到上一层，返回上级回到根目录，越界跳转不动。
    assert!(st.jump(1));
    assert_eq!(
        (st.folder_fid.as_str(), st.folder_name()),
        ("dir-a", "资料")
    );
    assert!(st.up());
    assert_eq!((st.folder_fid.as_str(), st.folder_stack.len()), ("", 0));
    assert!(!st.jump(3));
    assert!(!st.up());

    // 换目录后，针对旧目录的编辑与待确认动作必须一起作废。
    st.enter("dir-a", "资料");
    st.renaming = Some(("f1".into(), "旧.txt".into(), "新.txt".into()));
    st.moving = Some(("f1".into(), "旧.txt".into()));
    st.move_to = "dir-b".into();
    st.pending = Some(files::FileWrite::Mkdir {
        name: "新目录".into(),
    });
    assert!(st.enter("dir-b", "照片"));
    assert!(st.renaming.is_none() && st.moving.is_none() && st.pending.is_none());
    assert!(st.move_to.is_empty());
}

#[test]
fn group_file_names_reject_blank_and_path_characters_before_dispatch() {
    for bad in [
        "", "   ", ".", "..", "a/b", "a\\b", "上:传", "新?名", "a*b", "a\"b", "a<b", "a|b",
        "名\n字",
    ] {
        assert!(files::validate_name(bad).is_err(), "{bad:?} 应被拒绝");
    }
    assert_eq!(
        files::validate_name(" 报告 2024.pdf ").unwrap(),
        "报告 2024.pdf"
    );
    assert!(files::validate_name(&"名".repeat(100)).is_ok());
    assert!(files::validate_name(&"名".repeat(101)).is_err());
}

#[test]
fn group_file_writes_only_use_the_file_manager_channel_for_groups() {
    let (mut app, mut rx) = connected();
    let group = Key::of(app.chat.rooms.iter().find(|room| room.group).unwrap());
    let friend = Key::of(app.chat.rooms.iter().find(|room| !room.group).unwrap());

    let rename = files::FileWrite::Rename {
        fid: "f1".into(),
        from: "旧.txt".into(),
        to: "新.txt".into(),
    };
    files::submit(&mut app.chat, group, rename).unwrap();
    match rx.try_recv().unwrap() {
        IcaCommand::FileManagerCall {
            gin,
            event,
            args,
            expect_ack,
        } => {
            assert_eq!((gin, event.as_str(), expect_ack), (7, "rename", true));
            assert_eq!(args, vec![json!("f1"), json!("新.txt")]);
        }
        other => panic!("unexpected command: {other:?}"),
    }
    let mv = files::FileWrite::Move {
        fid: "f1".into(),
        name: "新.txt".into(),
        dir: "dir-b".into(),
        dir_name: "照片".into(),
    };
    files::submit(&mut app.chat, group, mv).unwrap();
    match rx.try_recv().unwrap() {
        IcaCommand::FileManagerCall { event, args, .. } => {
            assert_eq!(event, "mv");
            assert_eq!(args, vec![json!("f1"), json!("dir-b")]);
        }
        other => panic!("unexpected command: {other:?}"),
    }

    // 私聊没有群文件通道：不发命令，只给可读原因。
    let delete = files::FileWrite::Delete {
        fid: "f1".into(),
        name: "a.txt".into(),
    };
    let error = files::submit(&mut app.chat, friend, delete).unwrap_err();
    assert!(error.contains("群聊"), "unexpected error: {error}");
    assert!(rx.try_recv().is_err());
}

#[test]
fn offline_account_group_file_actions_never_fall_back_to_another_connection() {
    let (bridge, mut commands) = Bridge::simulated(2);
    let mut app = App {
        chat: Chat::new(Some(bridge)),
        ..Default::default()
    };
    for account in [1, 2] {
        inject(
            &mut app,
            account,
            "onlineData",
            json!([{"uin": 10000 + account, "online": true}]),
        );
        inject(&mut app, account, "setAllRooms", rooms());
    }
    // 账号 1 离线，但缓存群还留在列表里；账号 2 仍在线。
    inject(&mut app, 1, "setOffline", json!([]));
    let cached = app
        .chat
        .rooms
        .iter()
        .find(|room| room.account == 1 && room.group)
        .expect("离线账号的群仍应留在列表");
    let key = Key::of(cached);
    for rx in &mut commands {
        while rx.try_recv().is_ok() {}
    }

    let delete = files::FileWrite::Delete {
        fid: "f1".into(),
        name: "a.txt".into(),
    };
    let error = files::submit(&mut app.chat, key, delete).unwrap_err();
    assert!(error.contains("未提交"), "unexpected error: {error}");
    assert!(
        commands[1].try_recv().is_err(),
        "账号 1 的写操作不能落到账号 2 的连接"
    );

    // 列目录同样不能借道别的账号；失败原因写回该会话自己的提示。
    files::fetch_files(&mut app.chat, key);
    assert!(
        commands[1].try_recv().is_err(),
        "账号 1 的列目录不能落到账号 2 的连接"
    );
    assert!(
        app.chat.directory.extras.files[&key].notice.is_some(),
        "派发失败要留下可读提示"
    );
}

#[test]
fn stale_directory_responses_never_overwrite_the_new_folder() {
    let (mut app, mut rx) = connected();
    let key = Key::of(app.chat.rooms.iter().find(|room| room.group).unwrap());
    files::fetch_files(&mut app.chat, key);
    assert!(matches!(
        rx.try_recv(),
        Ok(IcaCommand::FileManagerCall { ref event, .. }) if event == "ls"
    ));
    // 进入子目录：旧条目、编辑与待确认动作立刻作废，并进入加载中。
    {
        let st = app.chat.directory.extras.files.entry(key).or_default();
        st.entries = vec![files::GroupFileEntry {
            fid: "old".into(),
            name: "旧目录文件".into(),
            ..Default::default()
        }];
        st.pending = Some(files::FileWrite::Delete {
            fid: "old".into(),
            name: "旧目录文件".into(),
        });
        assert!(st.enter("dir-b", "新目录"));
        assert!(st.entries.is_empty() && st.pending.is_none());
        assert!(!files::rows_visible(st), "加载中不能再渲染旧条目");
    }
    files::fetch_files(&mut app.chat, key);
    assert!(rx.try_recv().is_err(), "上一个请求没落下时不再发第二条 ls");
    // 旧目录的迟到回包：丢弃，并按新目录重拉。
    files::apply_list(
        &mut app.chat,
        key,
        &json!([
            {"fid":"a","name":"旧目录文件","is_dir":false,"size":1}
        ]),
    );
    {
        let st = &app.chat.directory.extras.files[&key];
        assert!(st.entries.is_empty(), "迟到的旧目录回包不能覆盖新目录");
        assert!(st.loading && !files::rows_visible(st));
    }
    match rx.try_recv().unwrap() {
        IcaCommand::FileManagerCall { event, args, .. } => {
            assert_eq!(event, "ls");
            assert_eq!(args[0], json!("dir-b"));
        }
        other => panic!("unexpected command: {other:?}"),
    }
    // 新目录的回包正常落地。
    files::apply_list(
        &mut app.chat,
        key,
        &json!([
            {"fid":"b","name":"新目录文件","is_dir":false,"size":2}
        ]),
    );
    let st = &app.chat.directory.extras.files[&key];
    assert_eq!(st.entries.len(), 1);
    assert_eq!(st.entries[0].name, "新目录文件");
    assert!(!st.loading && files::rows_visible(st));
}
