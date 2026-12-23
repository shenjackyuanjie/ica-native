use super::*;
use crate::ica::types::files::MessageFile;
use crate::model::Message;

const QUOTE: &str = "这里是引用附件的合成消息";
const SOURCE: &str = "synthetic-reference";

fn quote(id: u64) -> Message {
    Message {
        id,
        remote_id: "synthetic-message".into(),
        text: QUOTE.into(),
        author: "模拟发言人".into(),
        quote: Some("模拟原消息：附件".into()),
        quote_id: Some(SOURCE.into()),
        // 与真实已加载原消息故意冲突：不能拿旧签名、嵌套 fid 或本条附件作来源。
        wire: Some(Arc::new(json!({"replyMessage": {
            "_id": SOURCE, "content": "附件", "username": "模拟原消息",
            "file": {"type": "application/pdf", "url": "file:///tmp/untrusted", "fid": "old-fid"}
        }}))),
        ..Default::default()
    }
}

#[test]
fn quoted_attachment_download_resolves_in_its_account_and_stale_save_does_not_dispatch() {
    let (mut app, mut rx) = two_accounts();
    let key = key_of(&app, 2, -8);
    let origin = key.index(&app.chat).unwrap();
    app.chat.select(origin);
    let local = |fid: &str| MessageFile {
        file_type: "application/pdf".into(),
        name: Some("引用原件.pdf".into()),
        fid: Some(fid.into()),
        url: "file:///tmp/untrusted".into(),
        ..Default::default()
    };
    app.chat.rooms[origin].messages = vec![
        Message {
            id: 90,
            remote_id: SOURCE.into(),
            downloads: vec![local("actual-fid")],
            ..Default::default()
        },
        quote(91),
    ];
    let dir = tempfile::tempdir().unwrap();
    app.chat.preferences.download_dir = dir.path().to_string_lossy().into_owned();
    let mut h = Harness::with(Setup::new().size(1100, 800), app);
    h.settle();
    for channel in &mut rx {
        while channel.try_recv().is_ok() {}
    }

    h.secondary_click(Role::Label, QUOTE);
    h.click(Role::MenuItem, "下载引用附件");
    assert!(
        download_command(&mut rx[0]).is_none(),
        "另一账号不应收到文件请求"
    );
    let command = download_command(&mut rx[1]).expect("引用原件应请求群文件地址");
    assert!(
        matches!(&command, IcaCommand::FileManagerCall { gin: 8, .. }),
        "{command:?}"
    );
    assert_eq!(dispatched_fid(command), "actual-fid");
    inject(
        &mut h.app,
        2,
        "fileManagerResponse",
        json!({
            "gin": 8, "event": "download", "ack": [{"url": "https://ftn.qq.com/synthetic"}]
        }),
    );
    let job = &h.app.chat.transfers.jobs[0];
    assert_eq!(job.account, 2);
    assert_eq!(job.status, JobStatus::Downloading);
    assert_eq!(job.url.as_deref(), Some("https://ftn.qq.com/synthetic"));
    assert!(!job.open_after);

    h.secondary_click(Role::Label, QUOTE);
    let (dialog, _) = h
        .click(Role::MenuItem, "引用附件另存为")
        .file_dialog
        .unwrap();
    h.app.chat.rooms[origin].messages[0].downloads = vec![local("new-fid")];
    h.ctx.input.file_dialog = Some((dialog, vec![dir.path().to_owned()]));
    h.settle();
    h.get(Role::Status, "引用附件的账号、会话或来源已变化，未保存");
    assert_eq!(h.app.chat.transfers.jobs.len(), 1);
    assert!(
        download_command(&mut rx[1]).is_none(),
        "不能把已变更的另一份附件交给旧对话框保存"
    );
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}

fn download_command(rx: &mut UnboundedReceiver<IcaCommand>) -> Option<IcaCommand> {
    std::iter::from_fn(|| rx.try_recv().ok()).find(|command| {
        matches!(command, IcaCommand::FileManagerCall { event, .. } if event == "download")
            || matches!(command, IcaCommand::SocketApiCall { event, .. } if event == "getPrivateFileUrl")
    })
}

#[test]
fn quoted_attachment_save_as_writes_the_referenced_demo_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::with(Setup::new().size(1100, 980), App::default());
    h.click(Role::Button, "离线媒体样片");
    let room = h.app.chat.room_mut();
    let mut original = room
        .messages
        .iter()
        .find(|msg| {
            msg.downloads
                .iter()
                .any(|file| file.name.as_deref() == Some(SAMPLE_NOTE_NAME))
        })
        .unwrap()
        .clone();
    original.remote_id = SOURCE.into();
    room.messages = vec![original, quote(901)];
    h.settle();
    h.secondary_click(Role::Label, QUOTE);
    let (dialog, _) = h
        .click(Role::MenuItem, "引用附件另存为")
        .file_dialog
        .unwrap();
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
    h.ctx.input.file_dialog = Some((dialog, vec![dir.path().to_owned()]));
    h.settle();
    assert_eq!(
        fs::read(dir.path().join(SAMPLE_NOTE_NAME)).unwrap(),
        SAMPLE_NOTE
    );
    let jobs = &h.app.chat.transfers.jobs;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].status, JobStatus::Done);
    assert!(!jobs[0].open_after);
}
