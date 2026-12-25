mod progress;
mod quoted;

use super::storage::{safe_name, save, source, source_for_chat, validate};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{SystemTime, UNIX_EPOCH};

use cpui::Shortcut;
use cpui_test::{Harness, Role, Setup};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::App;
use crate::app::demo::bundled_demo_file;
use crate::bridge::Bridge;
use crate::directory::Key;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::media::transfers::{JobStatus, PendingResolve, TransferJob, queue::resolve_download};
use crate::model::{Chat, Mode};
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

#[test]
fn chat_upload_accepts_files_above_the_group_file_memory_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large-chat.bin");
    let file = fs::File::create(&path).unwrap();
    file.set_len(65 * 1024 * 1024).unwrap();

    assert!(source(&path).is_err(), "群文件内存路径仍保持 64 MiB 上限");
    let (name, size) = source_for_chat(&path).expect("普通聊天附件应走 4 GiB 分片上限");
    assert_eq!(name, "large-chat.bin");
    assert_eq!(size, 65 * 1024 * 1024);
}

const SAMPLE_NOTE_NAME: &str = "离线样片说明.md";
const SAMPLE_NOTE: &[u8] = include_bytes!("../../../app/demo/media-note.md");

fn button_near(h: &Harness<App>, anchor: &str, name: &str) -> (f32, f32) {
    let rect = h.get(Role::Label, anchor).rect();
    let y = rect.y + rect.h / 2.0;
    h.all(Role::Button)
        .into_iter()
        .filter(|button| button.name() == Some(name))
        .min_by(|a, b| {
            (a.center().1 - y)
                .abs()
                .total_cmp(&(b.center().1 - y).abs())
        })
        .expect("卡片操作按钮应可见")
        .center()
}

#[test]
fn bundled_demo_note_saves_from_its_file_card_while_unavailable_samples_stay_offline() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ica-native-bundled-note-{}-{unique}",
        std::process::id()
    ));
    let selected = root.join("selected");
    let default_dir = root.join("default");
    fs::create_dir_all(&selected).unwrap();
    fs::create_dir_all(&default_dir).unwrap();
    let mut h = Harness::with(Setup::new().size(1100, 980), App::default());
    h.app.chat.preferences.download_dir = default_dir.to_string_lossy().into_owned();
    h.click(Role::Button, "离线媒体样片");
    h.settle();

    // 随包文档不能借普通「下载」落进默认目录，必须由用户在另存对话框明确选择目录。
    let (x, y) = button_near(&h, SAMPLE_NOTE_NAME, "下载");
    h.click_at((x, y));
    h.settle();
    h.get(Role::Status, "请使用另存为并选择本地目录");
    assert!(h.app.chat.transfers.jobs.is_empty(), "未选目录不得创建任务");
    assert!(
        fs::read_dir(&selected).unwrap().next().is_none()
            && fs::read_dir(&default_dir).unwrap().next().is_none(),
        "未选目录不得写盘"
    );
    assert!(h.app.chat.transfers.video.is_none());

    let (x, y) = button_near(&h, SAMPLE_NOTE_NAME, "另存为");
    let (dialog, _) = h
        .click_at((x, y))
        .file_dialog
        .expect("随包文档应打开文件夹选择器");
    assert!(h.app.chat.transfers.jobs.is_empty(), "选择目录前不得保存");
    assert!(fs::read_dir(&selected).unwrap().next().is_none());
    h.ctx.input.file_dialog = Some((dialog, vec![selected.clone()]));
    h.settle();

    let job = h
        .app
        .chat
        .transfers
        .jobs
        .first()
        .expect("另存完成后应出现传输记录");
    assert_eq!(job.status, JobStatus::Done);
    assert_eq!(job.url, None);
    assert_eq!(job.file_name, SAMPLE_NOTE_NAME);
    assert_eq!(job.saved_name.as_deref(), Some(SAMPLE_NOTE_NAME));
    assert!(!job.open_after, "本地另存不交给外部程序打开");
    let saved = fs::read(selected.join(SAMPLE_NOTE_NAME)).unwrap();
    assert_eq!(saved, SAMPLE_NOTE, "落盘字节应与随包文档完全一致");
    assert!(h.app.chat.transfers.video.is_none(), "另存不应打开播放器");

    // 既有的不可用文件仍走离线提示，不创建成功任务，也不受影响地保留为对照。
    let (x, y) = button_near(&h, "拍摄清单.txt", "下载");
    h.click_at((x, y));
    h.settle();
    h.get(Role::Status, "离线演示附件没有远端地址");
    assert_eq!(h.app.chat.transfers.jobs.len(), 1);
    assert!(h.app.chat.transfers.video.is_none());

    h.shortcut(Shortcut::command('d').shift());
    h.settle();
    h.get(Role::Label, &format!("已完成：{SAMPLE_NOTE_NAME}"));
    assert_eq!(fs::read_dir(&selected).unwrap().count(), 1);
    assert!(
        fs::read_dir(&default_dir).unwrap().next().is_none(),
        "普通「下载」被拒绝后默认下载目录也不得出现文件"
    );
    drop(h);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bundled_demo_note_requires_demo_mode_empty_url_and_exact_synthetic_fid() {
    let chat = Chat::new(None);
    let room = chat
        .rooms
        .iter()
        .find(|room| room.name == "离线媒体样片")
        .unwrap();
    let files: Vec<_> = room
        .messages
        .iter()
        .flat_map(|message| &message.downloads)
        .collect();
    let note = files
        .iter()
        .find(|file| file.fid.as_deref() == Some("demo:media:sample-note"))
        .unwrap();
    assert_eq!(bundled_demo_file(Mode::Demo, note), Some(SAMPLE_NOTE));

    for mode in [Mode::ReadOnly, Mode::Live] {
        assert_eq!(bundled_demo_file(mode, note), None);
    }
    for url in ["file:///tmp/note.md", "http://localhost/note.md", " "] {
        let mut forged = (**note).clone();
        forged.url = url.into();
        assert_eq!(bundled_demo_file(Mode::Demo, &forged), None);
    }
    for fid in [Some("demo:media:file"), Some("../media-note.md"), None] {
        let mut forged = (**note).clone();
        forged.fid = fid.map(str::to_owned);
        assert_eq!(bundled_demo_file(Mode::Demo, &forged), None);
    }
    assert!(
        files.iter().all(|file| bundled_demo_file(Mode::Demo, file)
            == (file.fid.as_deref() == Some("demo:media:sample-note")).then_some(SAMPLE_NOTE)),
        "其余语音、视频和文件对照不得命中随包另存"
    );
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
            flash_batch: None,
            file_name: name.into(),
            url: None,
            folder: PathBuf::from("downloads"),
            saved_name: None,
            expected_size: None,
            progress: Arc::new(AtomicU64::new(0)),
            response_size: Arc::default(),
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
