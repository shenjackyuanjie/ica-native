use super::{edit_and_resend_message, submit_edit_then_recall};
use crate::handler::context::CommandContext;
use crate::http::BridgeHttpClients;
use crate::socketio_fixture::{accept_socket, ack_event, receive_text};
use crate::types::message::{ReplyMessage, SendMessage};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rust_socketio::{TransportType, asynchronous::ClientBuilder};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::{net::TcpListener, sync::mpsc, time::timeout};

#[tokio::test]
async fn edit_recall_only_runs_after_confirmed_submission_and_recall_failure_is_not_retryable() {
    let order = Arc::new(Mutex::new(Vec::new()));
    for accepted in [false, true] {
        order.lock().unwrap().clear();
        let submit_order = order.clone();
        let recall_order = order.clone();
        let result = submit_edit_then_recall(
            async move {
                submit_order.lock().unwrap().push("submit");
                if accepted {
                    Ok(())
                } else {
                    Err("超时".into())
                }
            },
            || async move {
                recall_order.lock().unwrap().push("recall");
                true
            },
        )
        .await;
        if accepted {
            assert_eq!(result, Ok(true));
            assert_eq!(*order.lock().unwrap(), ["submit", "recall"]);
        } else {
            assert!(result.is_err());
            assert_eq!(*order.lock().unwrap(), ["submit"]);
        }
    }

    // 提交已成功时撤回失败只标记撤回未成功，不能让整个编辑重发变成可重试的失败。
    assert_eq!(
        submit_edit_then_recall(async { Ok(()) }, || async { false }).await,
        Ok(false)
    );
}

#[tokio::test]
async fn edit_resend_posts_ordered_images_and_reply_before_recalling_the_source() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let socket_url = format!("ws://{address}");
    let api_base_url = format!("http://{address}");
    let connect = ClientBuilder::new(&socket_url)
        .transport_type(TransportType::Websocket)
        .reconnect(false)
        .connect_confirmed(Duration::from_secs(2));
    let (client, mut peer) = tokio::join!(connect, accept_socket(&listener));
    let client = client.unwrap();
    let mut message = SendMessage::new(
        "改后的正文".into(),
        -99,
        Some(ReplyMessage {
            msg_id: "quoted".into(),
            content: "被引用的正文".into(),
            sender_name: "发言者".into(),
            file: None,
            files: Vec::new(),
        }),
    );
    message.add_img(b"existing", "image/png");
    let images = [b"original".as_slice(), b"appended".as_slice()]
        .map(|bytes| ("image/png".to_owned(), Arc::from(bytes)))
        .into();
    let http = BridgeHttpClients::new().unwrap();
    let (tx, mut events) = mpsc::unbounded_channel();
    let event_tx = Some(tx);
    let context = CommandContext {
        client: &client,
        event_tx: &event_tx,
        bridge_key: "1",
        socket_url: &socket_url,
        api_base_url: &api_base_url,
        http: &http,
    };
    let bridge = async {
        ack_event(&mut peer, json!(["requestToken"]), json!(["test-token"])).await;
        let (stream, _) = listener.accept().await.unwrap();
        let mut request = BufReader::new(stream);
        let mut header = String::new();
        request.read_line(&mut header).await.unwrap();
        assert!(header.starts_with("POST /api/test-token/sendMessage "));
        let mut length: Option<usize> = None;
        loop {
            header.clear();
            assert!(request.read_line(&mut header).await.unwrap() > 0);
            if header == "\r\n" {
                break;
            }
            if let Some((name, value)) = header.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = Some(value.trim().parse().unwrap());
            }
        }
        let mut body = vec![0; length.unwrap()];
        request.read_exact(&mut body).await.unwrap();
        let payload: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["roomId"], -99);
        assert_eq!(payload["content"], "改后的正文");
        assert_eq!(payload["replyMessage"]["_id"], "quoted");
        let media = payload["media"].as_array().unwrap();
        let decoded = media
            .iter()
            .map(|image| {
                let encoded = image["b64"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("data:image/png;base64,")
                    .unwrap();
                STANDARD.decode(encoded).unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            decoded,
            [
                b"existing".to_vec(),
                b"original".to_vec(),
                b"appended".to_vec()
            ]
        );
        assert!(
            timeout(Duration::from_millis(30), receive_text(&mut peer))
                .await
                .is_err()
        );
        request
            .get_mut()
            .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let recall = receive_text(&mut peer).await;
        assert_eq!(
            serde_json::from_str::<Value>(recall.strip_prefix("42").unwrap()).unwrap(),
            json!(["deleteMessage", -99, "old"])
        );
    };
    timeout(Duration::from_secs(5), async {
        tokio::join!(
            bridge,
            edit_and_resend_message(context, message, images, "old".into())
        );
    })
    .await
    .expect("模拟 Bridge 应完成编辑提交与撤回请求");
    let event = events.try_recv().unwrap();
    assert_eq!(event.name(), "editSendResult");
    assert_eq!(event.payload()["accepted"], true);
}
