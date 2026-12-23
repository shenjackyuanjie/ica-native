//! 合成文件、模拟 Bridge、本地 HTTP：不读取账号配置，不访问 QQ。

use super::*;
use crate::{App, bridge::Bridge, features::resources::Tool, ica::BridgeEvent};
use axum::{Router, body::Bytes, http::StatusCode, routing::post};
use cpui::Window;
use cpui_test::{Harness, Role, Setup};
use std::{io::Write, thread, time::Instant};
use tokio::{net::TcpListener, sync::mpsc::UnboundedReceiver};

const MIB: usize = 1024 * 1024;

fn inject(chat: &mut Chat, account: usize, event: &str, data: Value) {
    let mut bridge = chat.bridge.take().unwrap();
    bridge.inject(BridgeEvent::from_protocol(account.to_string(), event, data));
    bridge.poll(
        &mut chat.rooms,
        &mut chat.selected,
        &mut chat.status,
        &mut chat.groups,
    );
    chat.bridge = Some(bridge);
    chat.route_updates();
}

fn fixture() -> (Harness<App>, Vec<UnboundedReceiver<IcaCommand>>) {
    let (bridge, commands) = Bridge::simulated(2);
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
            json!([[
                {"roomId": -7, "roomName": format!("测试群{account}"), "index":0,"utime":1,"priority":3,"unreadCount":0,"lastMessage":{}},
                {"roomId": 8, "roomName": format!("测试好友{account}"), "index":1,"utime":1,"priority":3,"unreadCount":0,"lastMessage":{}}
            ]]),
        );
    }
    chat.resources.browse.rebind(Some(Owner {
        account: 2,
        uin: 102,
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
    h.click(Role::Button, "新建闪传");
    h.settle();
    (h, commands)
}

fn advance(h: &mut Harness<App>, mut condition: impl FnMut(&mut Harness<App>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        h.settle();
        if condition(h) {
            return;
        }
        assert!(Instant::now() < deadline, "模拟闪传步骤超时");
        thread::sleep(Duration::from_millis(8));
    }
}

fn next(
    rx: &mut UnboundedReceiver<IcaCommand>,
) -> Option<(Value, oneshot::Sender<Result<Value, String>>)> {
    std::iter::from_fn(|| rx.try_recv().ok()).find_map(|command| match command {
        IcaCommand::QueryResource {
            event: "flashTransferRequest",
            request,
            result_tx,
        } => Some((request, result_tx)),
        _ => None,
    })
}

fn request(
    h: &mut Harness<App>,
    commands: &mut [UnboundedReceiver<IcaCommand>],
    action: &str,
) -> (Value, oneshot::Sender<Result<Value, String>>) {
    let mut matched = None;
    advance(h, |_| {
        assert!(next(&mut commands[0]).is_none(), "不得向主窗账号发出请求");
        matched = next(&mut commands[1]);
        matched.is_some()
    });
    let (request, reply) = matched.unwrap();
    assert_eq!(request["action"], action);
    (request, reply)
}

fn allow(h: &mut Harness<App>, commands: &mut [UnboundedReceiver<IcaCommand>]) {
    request(h, commands, "capabilities")
        .1
        .send(Ok(
            json!({"available":true, "client_upload_version":2, "uin":102}),
        ))
        .unwrap();
    advance(h, |h| h.app.chat.resources.flash_create.ready());
}

fn import(h: &mut Harness<App>, path: PathBuf) {
    start_import(&mut h.app.chat.resources.flash_create, vec![path]);
    advance(h, |h| h.app.chat.resources.flash_create.import.is_none());
}

#[test]
fn flash_create_uploads_two_bounded_slices_and_waits_for_submit_and_share_ack() {
    let (mut h, mut commands) = fixture();
    request(&mut h, &mut commands, "capabilities")
        .1
        .send(Ok(json!({"available":true, "uin":102})))
        .unwrap();
    h.settle();
    h.get(Role::Button, "重新检测");
    assert!(h.find(Role::Button, "创建并上传").is_none());
    h.click(Role::Button, "重新检测");
    allow(&mut h, &mut commands);

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("合成目录");
    std::fs::create_dir(&dir).unwrap();
    let mut file = std::fs::File::create(dir.join("demo.txt")).unwrap();
    file.write_all(&vec![b'a'; MIB]).unwrap();
    file.write_all(b"xyz").unwrap();
    drop(file);
    import(&mut h, dir);
    let state = &mut h.app.chat.resources.flash_create;
    draft::relocate(&mut state.entries, "合成目录", "整理完成").unwrap();
    assert!(draft::relocate(&mut state.entries, "整理完成", "整理完成/自身").is_err());
    assert_eq!(state.entries[1].relative, "整理完成/demo.txt");

    let runtime = runtime().unwrap();
    let (url, mut frames, server) = runtime.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = reqwest::Url::parse(&format!(
            "http://{}/sliceupload",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let (tx, frames) = mpsc::unbounded_channel();
        let router = Router::new().route(
            "/sliceupload",
            post(move |body: Bytes| {
                let tx = tx.clone();
                async move {
                    tx.send(body).unwrap();
                    (StatusCode::OK, &b"*success"[..])
                }
            }),
        );
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        (url, frames, task)
    });
    launch(state, runtime, slice::Uploader::simulated(url));
    let (create, reply) = request(&mut h, &mut commands, "create");
    assert_eq!(create["name"], "整理完成");
    assert_eq!(
        create["options"],
        json!({"total_file_count":1,"total_file_size":MIB+3,"first_level_item_count":1})
    );
    reply.send(Ok(created())).unwrap();
    let (register, reply) = request(&mut h, &mut commands, "add_files");
    assert_eq!(register["metadata_total"], 2);
    let metadata = &register["metadata"];
    assert_eq!(metadata[0]["name"], "整理完成");
    assert_eq!(metadata[0]["file_size"], MIB + 3);
    assert_eq!(metadata[0]["file_count"], 1);
    assert_eq!(metadata[1]["parent_id"], metadata[0]["cli_fileid"]);
    assert!(!register.to_string().contains("source_path"));
    reply.send(Ok(metadata.clone())).unwrap();
    let (apply, reply) = request(&mut h, &mut commands, "apply_upload");
    assert_eq!(apply["source"]["size"], MIB + 3);
    assert_eq!(apply["source"]["md5"], metadata[1]["md5"]);
    assert_eq!(apply["source"]["md5"], "eb56f446c69d753d50c2ff9fde1756cb");
    reply.send(Ok(json!({"upload_id":"local-ticket", "ukey":"synthetic-only", "appid":123, "file_id":"mock-file"}))).unwrap();
    let (complete, reply) = request(&mut h, &mut commands, "complete_file");
    assert_eq!(
        complete,
        json!({"action":"complete_file", "upload_id":"local-ticket"})
    );
    check_frames(&frames.try_recv().unwrap(), &frames.try_recv().unwrap());
    assert!(frames.try_recv().is_err());
    server.abort();
    reply.send(Ok(Value::Null)).unwrap();
    let (submit, reply) = request(&mut h, &mut commands, "submit");
    assert_eq!(submit["task_id"], "mock-task");
    assert!(h.app.chat.resources.flash_create.result.is_none());
    reply.send(Ok(Value::Null)).unwrap();
    advance(&mut h, |h| {
        h.app.chat.resources.flash_create.result.is_some()
    });
    h.get(Role::Button, "复制链接");
    assert!(h.find(Role::Button, "群 · 测试群1 (7)").is_none());
    h.click(Role::Button, "群 · 测试群2 (7)");
    h.click(Role::Button, "发送闪传卡片");
    let (share, reply) = request(&mut h, &mut commands, "send");
    assert_eq!(
        share,
        json!({"action":"send","fileset_id":"mock-fileset","target":7,"group":true})
    );
    reply
        .send(Ok(
            json!([{"result":0,"target":{"type":"group","target":"7"}}]),
        ))
        .unwrap();
    advance(&mut h, |h| {
        h.app.chat.resources.flash_create.share.is_none()
    });
    h.get(Role::Label, "已确认发送闪传卡片");
    h.click(Role::Button, "好友 · 测试好友2 (8)");
    h.click(Role::Button, "发送闪传卡片");
    let (share, reply) = request(&mut h, &mut commands, "send");
    assert_eq!(share["target"], 8);
    assert_eq!(share["group"], false);
    reply
        .send(Ok(
            json!([{"result":1,"target":{"type":"private","target":"u_fixture"}}]),
        ))
        .unwrap();
    advance(&mut h, |h| {
        h.app.chat.resources.flash_create.share.is_none()
    });
    assert!(h.find(Role::Label, "已确认发送闪传卡片").is_none());
    h.app
        .chat
        .resources
        .flash_create
        .result
        .as_mut()
        .unwrap()
        .expiry = Some(now());
    h.settle();
    h.get(Role::Label, "1 个文件 · 1.00 MiB · 已过期");
    assert!(!h.click(Role::Button, "发送闪传卡片").close_window);
    assert!(next(&mut commands[1]).is_none());
}

fn created() -> Value {
    json!({"task_id":"mock-task", "fileset_id":"mock-fileset", "share_link":"https://qfile.qq.com/q/DemoFixture", "expire_time":now() + 600})
}

fn field_bytes<'a>(data: &mut &'a [u8], tag: u64) -> &'a [u8] {
    assert_eq!(slice::read_varint(data), Some(tag << 3 | 2));
    let len = slice::read_varint(data).unwrap() as usize;
    let (head, tail) = data.split_at(len);
    *data = tail;
    head
}

fn integer(data: &mut &[u8], tag: u64) -> u64 {
    assert_eq!(slice::read_varint(data), Some(tag << 3));
    slice::read_varint(data).unwrap()
}

fn check_frames(first: &[u8], last: &[u8]) {
    let mut headers = Vec::new();
    for (mut data, offset, end) in [(first, 0, MIB - 1), (last, MIB, MIB + 2)] {
        assert_eq!(integer(&mut data, 1), 0);
        assert_eq!(integer(&mut data, 2), 123);
        assert_eq!(integer(&mut data, 3), 2);
        let mut fields = field_bytes(&mut data, 107);
        assert!(data.is_empty());
        assert_eq!(field_bytes(&mut fields, 1), b"");
        assert_eq!(field_bytes(&mut fields, 2), b"synthetic-only");
        assert_eq!(integer(&mut fields, 3), offset as u64);
        assert_eq!(integer(&mut fields, 4), end as u64);
        let sum = field_bytes(&mut fields, 5);
        let mut state = field_bytes(&mut fields, 6);
        let prefix = field_bytes(&mut state, 1);
        let whole = field_bytes(&mut state, 1);
        assert!(state.is_empty());
        let body = field_bytes(&mut fields, 7);
        assert!(fields.is_empty());
        assert_eq!(body.len(), end - offset + 1);
        assert_eq!(sum, <sha1::Sha1 as sha1::Digest>::digest(body).as_slice());
        if offset == 0 {
            assert!(body.iter().all(|c| *c == b'a'));
        } else {
            assert_eq!(body, b"xyz");
        }
        headers.push((prefix, whole));
    }
    assert_eq!(headers[0], headers[1]);
    // 公共 oicq 1.26.33 的 hashNTMedia 对该合成文件的结果。
    assert_eq!(
        hex::encode(headers[0].0),
        "0a560be70dd43f123a08f3519016b87dfc0a1eb6"
    );
    assert_eq!(
        hex::encode(headers[0].1),
        "fcad4c71513f9a1927303ed1630c5a8280040c14"
    );
}

#[test]
fn flash_create_cancel_and_rejected_submit_never_unlock_sharing() {
    let (mut h, mut commands) = fixture();
    allow(&mut h, &mut commands);
    let file = tempfile::NamedTempFile::with_suffix(".txt").unwrap();
    import(&mut h, file.path().to_path_buf());
    h.click(Role::Button, "创建并上传");
    request(&mut h, &mut commands, "create")
        .1
        .send(Ok(created()))
        .unwrap();
    let (_, late) = request(&mut h, &mut commands, "add_files");
    h.click(Role::Button, "取消上传");
    let (release, reply) = request(&mut h, &mut commands, "release_upload");
    assert_eq!(release["task_id"], "mock-task");
    reply.send(Ok(Value::Null)).unwrap();
    let _ = late.send(Ok(json!([])));
    assert!(h.find(Role::Button, "发送闪传卡片").is_none());
    assert!(next(&mut commands[1]).is_none());

    // 重试从新文件集开始。零字节文件走控制确认，不访问网络直传端。
    h.click(Role::Button, "创建并上传");
    request(&mut h, &mut commands, "create")
        .1
        .send(Ok(created()))
        .unwrap();
    let (add, reply) = request(&mut h, &mut commands, "add_files");
    reply.send(Ok(add["metadata"].clone())).unwrap();
    request(&mut h, &mut commands, "apply_upload")
        .1
        .send(Ok(
            json!({"upload_id":"local-ticket", "ukey":"", "appid":0, "file_id":"mock-file"}),
        ))
        .unwrap();
    request(&mut h, &mut commands, "complete_file")
        .1
        .send(Ok(Value::Null))
        .unwrap();
    let (_, reply) = request(&mut h, &mut commands, "submit");
    reply.send(Err("敏感合成凭据不得进入界面".into())).unwrap();
    request(&mut h, &mut commands, "release_upload")
        .1
        .send(Ok(Value::Null))
        .unwrap();
    assert!(h.app.chat.resources.flash_create.result.is_none());
    h.get(
        Role::Label,
        "Bridge 未确认最终提交；请先核对远端结果，避免重复创建",
    );
    assert!(h.find(Role::Button, "发送闪传卡片").is_none());
    assert!(next(&mut commands[1]).is_none());

    h.click(Role::Button, "创建并上传");
    let (_, late) = request(&mut h, &mut commands, "create");
    inject(&mut h.app.chat, 2, "socketDisconnected", Value::Null);
    let _ = late.send(Ok(created()));
    h.settle();
    assert!(h.app.chat.resources.flash_create.job.is_none());
    assert!(h.app.chat.resources.flash_create.result.is_none());
    assert!(next(&mut commands[1]).is_none());
    inject(
        &mut h.app.chat,
        2,
        "onlineData",
        json!([{"uin":102,"online":true}]),
    );
    allow(&mut h, &mut commands);
    assert!(h.app.chat.resources.flash_create.entries.is_empty());
    assert!(next(&mut commands[1]).is_none());
}
