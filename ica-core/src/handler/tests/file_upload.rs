use super::*;
use crate::{BridgeConfig, BridgeEvent, ICA_PROTOCOL_VERSION, IcaCommand, run_bridge};
use ed25519_dalek::{Signature, SigningKey, Verifier};
use futures_util::{SinkExt, StreamExt};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, accept_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

fn payload(value: JsonValue) -> Payload {
    Payload::Text(vec![value])
}

#[tokio::test]
async fn resume_skips_uploaded_chunks_and_complete_upload_sends_none() {
    let data = vec![7_u8; CHUNK_SIZE * 2 + 1];
    let calls = Arc::new(Mutex::new(Vec::new()));
    let hash = upload_file_with("fixture.bin", &data, {
        let calls = calls.clone();
        move |event, args, _| {
            let calls = calls.clone();
            let event = event.to_string();
            let offset = args
                .get(1)
                .and_then(JsonValue::as_u64)
                .map(|value| value as usize);
            calls.lock().unwrap().push((event.clone(), offset));
            std::future::ready(if event == "requestUpload" {
                Ok(payload(json!({"allSuccess": false, "uploaded": [0]})))
            } else {
                Ok(payload(json!(true)))
            })
        }
    })
    .await
    .unwrap();
    assert_eq!(hash, sha256(&data));
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            ("requestUpload".into(), None),
            ("uploadFile".into(), Some(CHUNK_SIZE)),
            ("uploadFile".into(), Some(CHUNK_SIZE * 2)),
        ]
    );

    // Bridge 报告全部就绪时不再重传任何分片。
    let complete_calls = Arc::new(Mutex::new(Vec::new()));
    upload_file_with("fixture.bin", b"already uploaded", {
        let complete_calls = complete_calls.clone();
        move |event, _, _| {
            complete_calls.lock().unwrap().push(event.to_string());
            std::future::ready(Ok(payload(json!({"allSuccess": true, "uploaded": []}))))
        }
    })
    .await
    .unwrap();
    assert_eq!(*complete_calls.lock().unwrap(), ["requestUpload"]);
}

#[tokio::test]
async fn chunk_failures_retry_three_times_and_never_report_success() {
    // Bridge 明确拒绝分片：重试 3 次后失败，错误里带上失败的偏移量。
    let calls = Arc::new(Mutex::new(Vec::new()));
    let error = upload_file_with("fixture.bin", b"new file", {
        let calls = calls.clone();
        move |event, _, _| {
            calls.lock().unwrap().push(event.to_string());
            std::future::ready(if event == "requestUpload" {
                Ok(payload(json!({"allSuccess": false, "uploaded": []})))
            } else {
                Ok(payload(json!(false)))
            })
        }
    })
    .await
    .unwrap_err();
    assert!(error.contains("offset=0"));
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.as_str() == "uploadFile")
            .count(),
        3
    );

    // 传输层超时同样重试 3 次，最终返回超时错误而不是伪造成功。
    let attempts = Arc::new(Mutex::new(0));
    let error = upload_file_with("fixture.bin", b"new file", {
        let attempts = attempts.clone();
        move |event, _, _| {
            let attempts = attempts.clone();
            let event = event.to_string();
            std::future::ready(if event == "requestUpload" {
                Ok(payload(json!({"allSuccess": false, "uploaded": []})))
            } else {
                *attempts.lock().unwrap() += 1;
                Err(AckError {
                    event,
                    failure: crate::ack::AckFailure::Timeout,
                })
            })
        }
    })
    .await
    .unwrap_err();
    assert!(error.contains("ACK 等待超时"));
    assert_eq!(*attempts.lock().unwrap(), 3);
}

#[test]
fn malformed_resume_state_is_rejected_instead_of_reuploading_from_a_guess() {
    for value in [
        json!({}),
        json!({"allSuccess": "no", "uploaded": []}),
        json!({"allSuccess": false, "uploaded": "0"}),
        json!({"allSuccess": false, "uploaded": [-1]}),
    ] {
        assert!(matches!(
            parse_upload_status(&payload(value)).unwrap_err().failure,
            crate::ack::AckFailure::InvalidResponse(_)
        ));
    }
}

const FIXTURE_NAME: &str = "合成附件.bin";
const FIXTURE_ROOM: i64 = -41;
const FIXTURE_BRIDGE: &str = "attachment-loopback";
type Peer = WebSocketStream<TcpStream>;

struct FixtureFile(PathBuf);

impl FixtureFile {
    fn new(data: &[u8]) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "ica-native-attachment-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        let fixture = Self(directory);
        fs::write(fixture.path(), data).unwrap();
        fixture
    }

    fn path(&self) -> PathBuf {
        self.0.join(FIXTURE_NAME)
    }
}

impl Drop for FixtureFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.path());
        let _ = fs::remove_dir(&self.0);
    }
}

async fn receive_text(peer: &mut Peer) -> String {
    peer.next()
        .await
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap()
        .to_string()
}

async fn send_text(peer: &mut Peer, text: impl Into<String>) {
    peer.send(Message::text(text.into())).await.unwrap();
}

fn request_frame(frame: &str, prefix: &str) -> (u32, JsonValue) {
    let raw = frame.strip_prefix(prefix).expect("预期带 ACK 的请求");
    let (id, _) = raw.split_once('[').unwrap();
    (
        id.parse().unwrap(),
        serde_json::from_str(&raw[id.len()..]).unwrap(),
    )
}

async fn authorized_socket(listener: &TcpListener, signing_key: &SigningKey) -> Peer {
    let (stream, _) = listener.accept().await.unwrap();
    // 夹具限额容纳固定 512 KiB 二进制分片，但容纳不了整数数组；不改任何生产限额。
    let config = WebSocketConfig::default().max_message_size(Some(600 * 1024));
    let mut peer = accept_async_with_config(stream, Some(config))
        .await
        .unwrap();
    send_text(
        &mut peer,
        r#"0{"sid":"engine-fixture","upgrades":[],"pingInterval":10000,"pingTimeout":5000}"#,
    )
    .await;
    assert_eq!(receive_text(&mut peer).await, "3");
    assert_eq!(receive_text(&mut peer).await, "40");
    send_text(&mut peer, r#"40{"sid":"main-fixture"}"#).await;
    let challenge = [19; 16];
    let auth_args =
        json!(["requireAuth",hex::encode(challenge),{"protocolVersion":ICA_PROTOCOL_VERSION}]);
    send_text(&mut peer, format!("42{auth_args}")).await;
    let frame = receive_text(&mut peer).await;
    let auth: JsonValue = serde_json::from_str(frame.strip_prefix("42").unwrap()).unwrap();
    assert_eq!(auth[0], "auth");
    assert_eq!(auth[2], "main");
    let bytes: [u8; 64] = hex::decode(auth[1].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    signing_key
        .verifying_key()
        .verify(&challenge, &Signature::from_bytes(&bytes))
        .unwrap();
    send_text(&mut peer, r#"42["authSucceed",{}]"#).await;
    send_text(&mut peer, r#"42["onlineData",{"uin":1,"online":true}]"#).await;
    peer
}

async fn event_named(events: &mut mpsc::UnboundedReceiver<BridgeEvent>, name: &str) -> BridgeEvent {
    loop {
        let event = events.recv().await.unwrap();
        assert_ne!(
            event.name(),
            "socketDisconnected",
            "上传时主连接必须保持活跃"
        );
        if event.name() == name {
            return event;
        }
    }
}

async fn submit_fixture(data: &[u8], change_during_upload: bool) {
    let fixture = FixtureFile::new(data);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let signing_key = SigningKey::from_bytes(&[72; 32]);
    let cfg = BridgeConfig {
        name: FIXTURE_BRIDGE.into(),
        enable: true,
        url: format!("ws://{}", listener.local_addr().unwrap()),
        private_key: hex::encode(signing_key.to_bytes()),
        allow_protocol_mismatch: false,
    };
    let (commands, rx) = mpsc::unbounded_channel();
    let (tx, mut events) = mpsc::unbounded_channel();
    let (stop, stopped) = oneshot::channel();
    let (observed, observed_rx) = oneshot::channel();
    let server = async {
        let mut peer = authorized_socket(&listener, &signing_key).await;
        let (id, request) = request_frame(&receive_text(&mut peer).await, "42");
        let hash = sha256(data);
        assert_eq!(
            request,
            json!(["requestUpload", FIXTURE_NAME, hash, data.len()])
        );
        if change_during_upload {
            // 首次读盘已经完成且尚未收到上传 ACK；覆盖同尺寸的合成文件。
            fs::write(fixture.path(), vec![3; data.len()]).unwrap();
        }
        // 成功场景中 Bridge 已有末尾分片：进度计算不能把偏移量当成上传字节数。
        let uploaded = if change_during_upload {
            vec![]
        } else {
            vec![CHUNK_SIZE]
        };
        send_text(
            &mut peer,
            format!(
                "43{id}{}",
                json!([{"allSuccess": false, "uploaded": uploaded}])
            ),
        )
        .await;
        if !change_during_upload {
            for (index, chunk) in data.chunks(CHUNK_SIZE).enumerate() {
                if uploaded.contains(&(index * CHUNK_SIZE)) {
                    continue;
                }
                let (id, part) = request_frame(&receive_text(&mut peer).await, "451-");
                assert_eq!(
                    part,
                    json!(["uploadFile", hash, index * CHUNK_SIZE, {"_placeholder":true,"num":0}, sha256(chunk)])
                );
                let frame = peer.next().await.unwrap().unwrap();
                assert!(frame.is_binary());
                assert_eq!(frame.into_data().as_ref(), chunk);
                if index == 0 {
                    // 不先 ACK：上传等待期间同一主连接仍须回答 Engine.IO 心跳。
                    send_text(&mut peer, "2").await;
                    assert_eq!(receive_text(&mut peer).await, "3");
                }
                send_text(&mut peer, format!("43{id}[true]")).await;
            }
            let frame = receive_text(&mut peer).await;
            let submitted: JsonValue =
                serde_json::from_str(frame.strip_prefix("42").unwrap()).unwrap();
            assert_eq!(submitted[0], "sendMessage");
            let message = &submitted[1];
            assert_eq!(message["roomId"], FIXTURE_ROOM);
            assert_eq!(message["content"], "附件正文");
            assert_eq!(
                message["file"],
                json!({"path":hash,"size":data.len(),"type":"application/octet-stream"})
            );
            observed.send(()).unwrap();
        }
        // 停止前下一帧只允许是主动关闭：不多提交、不在失败后提交。
        assert_eq!(receive_text(&mut peer).await, "41");
    };
    let caller = async {
        event_named(&mut events, "onlineData").await;
        commands
            .send(IcaCommand::SendFileMessage {
                room_id: FIXTURE_ROOM,
                content: "附件正文".into(),
                reply_to: None,
                mentions: vec![],
                file_name: FIXTURE_NAME.into(),
                file_type: "application/octet-stream".into(),
                file: fs::File::open(fixture.path()).unwrap(),
                file_size: data.len() as u64,
            })
            .unwrap();
        if change_during_upload {
            let failure = event_named(&mut events, "commandFailed").await;
            assert_eq!(failure.bridge_key, FIXTURE_BRIDGE);
            assert_eq!(failure.payload()["roomId"], FIXTURE_ROOM);
            assert_eq!(failure.payload()["kind"], "sendFileMessage");
            assert_eq!(failure.payload()["status"], "uploadFailed");
            assert_eq!(failure.payload()["message"], "文件已变化，请重新选择");
        } else {
            for expected in [
                json!(null),
                json!(data.len() - CHUNK_SIZE),
                json!(data.len()),
            ] {
                let frame = event_named(&mut events, "fileUploadProgress").await;
                assert_eq!(frame.payload()["uploaded"], expected);
            }
            let done = event_named(&mut events, "fileUploadCompleted").await;
            assert_eq!(done.payload()["roomId"], FIXTURE_ROOM);
            observed_rx.await.unwrap();
        }
        stop.send(()).unwrap();
    };
    let ((), (), result) = timeout(Duration::from_secs(5), async {
        tokio::join!(server, caller, run_bridge(stopped, &cfg, tx, rx))
    })
    .await
    .expect("普通附件回环未及时结束");
    result.unwrap();
}

#[tokio::test]
async fn streamed_attachment_resumes_and_reports_confirmed_bytes_before_submission() {
    let data = vec![31; CHUNK_SIZE + 17];
    submit_fixture(&data, false).await;
}

#[tokio::test]
async fn file_changed_after_hash_is_not_submitted_to_the_room() {
    submit_fixture(b"normal attachment fixture", true).await;
}
