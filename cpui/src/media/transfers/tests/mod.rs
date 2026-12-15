use super::storage::{safe_name, save, source, validate};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::mpsc::UnboundedReceiver;

use crate::App;
use crate::bridge::Bridge;
use crate::directory::Key;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::media::transfers::{JobStatus, PendingResolve, TransferJob, queue::resolve_download};
use crate::model::Chat;
use serde_json::{Value, json};

#[test]
fn file_storage_rejects_unsafe_inputs_and_never_overwrites_existing_files() {
    assert!(safe_name("report.pdf"));
    assert!(!safe_name("../evil.txt"));
    assert!(!safe_name("CON.txt"));
    assert!(!safe_name("bad:name.zip"));
    assert!(validate("https://c2cpicdw.qpic.cn/gchatpic_new/file").is_ok());
    assert!(validate("https://evil.example.com/payload.exe").is_err());
    assert!(validate("file:///etc/passwd").is_err());

    let uniq = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ica-native-tx-{uniq}"));
    fs::create_dir_all(&dir).unwrap();
    let first = save(&dir, "note.txt", b"hello").unwrap();
    let second = save(&dir, "note.txt", b"world").unwrap();
    assert_eq!(first, "note.txt");
    assert_eq!(second, "note (1).txt");
    let first_path = dir.join(&first);
    let (name, size) = source(&first_path).unwrap();
    assert_eq!(name, "note.txt");
    assert_eq!(size, 5);
    let _ = fs::remove_dir_all(&dir);
}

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
        {"roomId":-7,"roomName":"甲群","priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}},
        {"roomId":-8,"roomName":"乙群","priority":1,"index":0,"utime":1,"unreadCount":0,"lastMessage":{}}
    ]])
}

/// 两个账号都在线，各自带同样的两个群：串号问题只有在账号边界上才看得出来。
fn two_accounts() -> (App, Vec<UnboundedReceiver<IcaCommand>>) {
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
    // 列表刷新会顺带为首屏拉一次历史，这里只关心下载链自己的命令。
    for rx in &mut commands {
        while rx.try_recv().is_ok() {}
    }
    (app, commands)
}

fn job(chat: &mut Chat, id: u64, account: usize, name: &str) -> u64 {
    chat.transfers.jobs.insert(
        0,
        TransferJob {
            id,
            account,
            file_name: name.into(),
            url: None,
            folder: PathBuf::from("downloads"),
            saved_name: None,
            expected_size: None,
            progress: Arc::new(AtomicU64::new(0)),
            status: JobStatus::ResolvingUrl,
            error: None,
            open_after: false,
            rx: None,
        },
    );
    id
}

fn key_of(app: &App, account: usize, remote: i64) -> Key {
    Key::of(
        app.chat
            .rooms
            .iter()
            .find(|room| room.account == account && room.remote_id == remote)
            .expect("用例房间应存在"),
    )
}

/// 取一条地址解析命令里的文件 ID，顺便校验事件名与通道。
fn dispatched_fid(command: IcaCommand) -> String {
    let (event, args) = match command {
        IcaCommand::FileManagerCall { event, args, .. }
        | IcaCommand::SocketApiCall { event, args, .. } => (event, args),
        other => panic!("unexpected command: {other:?}"),
    };
    assert!(matches!(event.as_str(), "download" | "getPrivateFileUrl"));
    args.first()
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn ok_job(app: &App, id: u64) -> &TransferJob {
    app.chat
        .transfers
        .jobs
        .iter()
        .find(|job| job.id == id)
        .expect("任务应存在")
}

#[test]
fn address_responses_settle_their_own_file_even_when_they_arrive_out_of_order() {
    let (mut app, mut rx) = two_accounts();
    let first = key_of(&app, 1, -7);
    let second = key_of(&app, 1, -8);
    let a = job(&mut app.chat, 1, 1, "a.txt");
    let b = job(&mut app.chat, 2, 1, "b.txt");
    resolve_download(
        &mut app.chat,
        PendingResolve {
            job_id: a,
            key: first,
            fid: "fid-a".into(),
            group: true,
        },
    );
    resolve_download(
        &mut app.chat,
        PendingResolve {
            job_id: b,
            key: second,
            fid: "fid-b".into(),
            group: true,
        },
    );
    // 两个群各自在途；同一个群再来一个只能排队，不能同时发两条。
    let c = job(&mut app.chat, 3, 1, "c.txt");
    let queued = resolve_download(
        &mut app.chat,
        PendingResolve {
            job_id: c,
            key: first,
            fid: "fid-c".into(),
            group: true,
        },
    );
    assert!(queued.contains("排队"), "unexpected notice: {queued}");
    assert_eq!(
        dispatched_fid(rx[0].try_recv().unwrap()),
        "fid-a",
        "第一个群先派发自己的请求"
    );
    assert_eq!(dispatched_fid(rx[0].try_recv().unwrap()), "fid-b");
    assert!(rx[0].try_recv().is_err(), "同群第二条必须等前一个回包");

    // 回包顺序颠倒：先回群 8，再回群 7。
    inject(
        &mut app,
        1,
        "fileManagerResponse",
        json!({"gin": 8, "event": "download", "ack": [{"url": "https://example.invalid/b"}]}),
    );
    assert_eq!(ok_job(&app, b).status, JobStatus::Downloading);
    assert_eq!(
        ok_job(&app, b).url.as_deref(),
        Some("https://example.invalid/b")
    );
    assert_eq!(ok_job(&app, a).status, JobStatus::ResolvingUrl);
    inject(
        &mut app,
        1,
        "fileManagerResponse",
        json!({"gin": 7, "event": "download", "ack": [{"url": "https://example.invalid/a"}]}),
    );
    assert_eq!(
        ok_job(&app, a).url.as_deref(),
        Some("https://example.invalid/a")
    );
    assert_eq!(
        dispatched_fid(rx[0].try_recv().unwrap()),
        "fid-c",
        "前一个回包到了才派发排队的那条"
    );
}

#[test]
fn resolution_never_borrows_another_account_or_drops_it_on_disconnect() {
    let (mut app, mut rx) = two_accounts();
    let mine = key_of(&app, 1, -7);
    let other = key_of(&app, 2, -8);
    let a = job(&mut app.chat, 1, 1, "a.txt");
    let b = job(&mut app.chat, 2, 2, "b.txt");
    resolve_download(
        &mut app.chat,
        PendingResolve {
            job_id: a,
            key: mine,
            fid: "fid-a".into(),
            group: true,
        },
    );
    resolve_download(
        &mut app.chat,
        PendingResolve {
            job_id: b,
            key: other,
            fid: "fid-b".into(),
            group: true,
        },
    );
    assert_eq!(dispatched_fid(rx[0].try_recv().unwrap()), "fid-a");
    assert_eq!(dispatched_fid(rx[1].try_recv().unwrap()), "fid-b");
    // 账号 1 断开只结算自己的在途解析，账号 2 仍保留等待中的请求。
    app.chat.transfers.reset(1, false);
    assert_eq!(ok_job(&app, a).status, JobStatus::Failed);
    assert_eq!(ok_job(&app, a).error.as_deref(), Some("连接已断开"));
    assert_eq!(
        ok_job(&app, b).status,
        JobStatus::ResolvingUrl,
        "别的账号正在解析的请求不能被一起丢掉"
    );
    // 账号 1 离线后群还在缓存里；新的地址解析必须直接失败，不能落到账号 2 的连接。
    inject(&mut app, 1, "setOffline", json!([]));
    let c = job(&mut app.chat, 3, 1, "c.txt");
    let offline_key = key_of(&app, 1, -8);
    let notice = resolve_download(
        &mut app.chat,
        PendingResolve {
            job_id: c,
            key: offline_key,
            fid: "fid-c".into(),
            group: true,
        },
    );
    assert!(notice.contains("未请求"), "unexpected notice: {notice}");
    assert!(
        rx[0].try_recv().is_err() && rx[1].try_recv().is_err(),
        "账号 1 的下载地址请求不能落到任何连接"
    );
    let failed = ok_job(&app, c);
    assert_eq!(failed.status, JobStatus::Failed);
    assert!(
        failed
            .error
            .as_deref()
            .is_some_and(|error| error.contains("未请求")),
        "失败原因要写清是没提交出去"
    );
    assert_eq!(ok_job(&app, b).status, JobStatus::ResolvingUrl);
    inject(
        &mut app,
        2,
        "fileManagerResponse",
        json!({"gin": 8, "event": "download", "ack": [{"url": "https://example.invalid/b"}]}),
    );
    assert_eq!(ok_job(&app, b).status, JobStatus::Downloading);
    assert_eq!(
        ok_job(&app, b).url.as_deref(),
        Some("https://example.invalid/b")
    );
}

#[test]
fn automatic_download_only_uses_the_visible_message_in_the_receiving_account() {
    let (mut app, _commands) = two_accounts();
    let packet = |id: &str, hide: bool| json!([{"roomId":-7,"message":{"_id":id,"username":"甲","content":"附件","hide":hide,"file":{"type":"file","name":"测试.txt","url":"https://files.qq.com/test"},"files":[{"type":"file","name":"测试.txt","url":"https://files.qq.com/test"}]}}]);
    for room in &mut app.chat.rooms {
        room.auto_download = Some(room.account == 1);
        room.download_path = Some(format!("测试目录{}", room.account));
    }
    inject(&mut app, 2, "addMessage", packet("B", false));
    inject(&mut app, 1, "addMessage", packet("隐藏", true));
    assert!(app.chat.transfers.jobs.is_empty());
    inject(&mut app, 1, "addMessage", packet("A", false));
    let jobs = &app.chat.transfers.jobs;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].account, 1);
    assert_eq!(jobs[0].folder, PathBuf::from("测试目录1"));
}
