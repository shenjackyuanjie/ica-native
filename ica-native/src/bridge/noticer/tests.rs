mod runtime;

use super::*;
use crate::bridge::config::Connection;
use crate::bridge::gateway::{Gateway, InboundMessage, InboundReply};
use crate::ica::{BridgeEvent, BridgeHandle, IcaCommand};
use ica_config::noticer::NoticerBridgeConfig;
use ica_config::{IcaBridge, IcaCfg};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

struct Spec {
    id: usize,
    name: &'static str,
    token: &'static str,
    rooms: Vec<(&'static str, i64)>,
    uin: i64,
    directory: Vec<i64>,
    ready: bool,
}

fn spec(id: usize, name: &'static str, token: &'static str) -> Spec {
    Spec {
        id,
        name,
        token,
        rooms: Vec::new(),
        uin: i64::from(id as i32) + 1000,
        directory: Vec::new(),
        ready: true,
    }
}

struct TestServer {
    handle: NoticerHandle,
    runtime: Runtime,
    gateway: Arc<Gateway>,
    port: u16,
    receivers: HashMap<usize, mpsc::UnboundedReceiver<IcaCommand>>,
    client: reqwest::Client,
}

impl TestServer {
    fn start(specs: Vec<Spec>, tune: impl FnOnce(&mut NoticerConfig)) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let gateway = Gateway::new();
        let mut receivers = HashMap::new();
        let mut cfg = IcaCfg::default();
        cfg.noticer.enabled = true;
        cfg.noticer.host = "127.0.0.1".to_string();
        cfg.noticer.port = 0;
        tune(&mut cfg.noticer);
        let mut connections = Vec::new();
        for item in specs {
            gateway.register(item.id, item.name.to_string());
            let (tx, rx) = mpsc::unbounded_channel();
            gateway.install_handle(item.id, BridgeHandle::new(item.id.to_string(), tx));
            receivers.insert(item.id, rx);
            if item.ready {
                mark_ready(&gateway, item.id, item.uin, &item.directory);
            }
            let rooms = item
                .rooms
                .into_iter()
                .map(|(name, room_id)| {
                    (
                        name.to_string(),
                        NoticerRoom {
                            room_id,
                            description: String::new(),
                        },
                    )
                })
                .collect::<BTreeMap<_, _>>();
            cfg.bridges.push(IcaBridge {
                name: item.name.to_string(),
                url: "wss://example.invalid".to_string(),
                private_key: "00".repeat(32),
                enable: true,
                allow_protocol_mismatch: false,
                noticer: NoticerBridgeConfig {
                    token: item.token.to_string(),
                    allow_direct: true,
                    rooms,
                },
            });
            connections.push(Connection {
                name: item.id.to_string(),
                key: item.name.to_string(),
                label: item.name.to_string(),
                url: "wss://example.invalid".to_string(),
                private_key: "00".repeat(32),
                enable: true,
                allow_protocol_mismatch: false,
            });
        }
        let handle = start(&runtime, &cfg, &connections, Arc::clone(&gateway));
        let port = wait_port(&handle);
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        Self {
            handle,
            runtime,
            gateway,
            port,
            receivers,
            client,
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.handle.stop();
        let _ = &self.runtime;
    }
}

fn wait_port(handle: &NoticerHandle) -> u16 {
    for _ in 0..300 {
        match handle.status() {
            NoticerStatus::Running { port, .. } => return port,
            NoticerStatus::Failed(error) | NoticerStatus::InvalidConfig(error) => {
                panic!("Noticer 未启动: {error}")
            }
            NoticerStatus::Starting | NoticerStatus::Disabled => {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    panic!("等待 Noticer 监听超时: {:?}", handle.status());
}

fn mark_ready(gateway: &Gateway, account: usize, uin: i64, rooms: &[i64]) {
    gateway.observe(
        account,
        &BridgeEvent::from_protocol("test", "authSucceed", json!([])),
    );
    gateway.observe(
        account,
        &BridgeEvent::from_protocol("test", "onlineData", json!([{"uin": uin, "online": true}])),
    );
    let room_rows = rooms
        .iter()
        .map(|room_id| json!({"roomId": room_id}))
        .collect::<Vec<_>>();
    gateway.observe(
        account,
        &BridgeEvent::from_protocol("test", "setAllRooms", json!([room_rows])),
    );
}

async fn http_json(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    token: Option<&str>,
    idempotency_key: Option<&str>,
    body: Option<&Value>,
) -> (reqwest::StatusCode, HeaderMap, Value) {
    let mut builder = client.request(method, url);
    if let Some(token) = token {
        builder = builder.bearer_auth(token);
    }
    if let Some(key) = idempotency_key {
        builder = builder.header("idempotency-key", key);
    }
    if let Some(body) = body {
        builder = builder.json(body);
    }
    let response = builder.send().await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let value = response.json::<Value>().await.unwrap_or(Value::Null);
    (status, headers, value)
}

async fn receive_send(
    rx: &mut mpsc::UnboundedReceiver<IcaCommand>,
) -> (
    NoticerSendPayload,
    tokio::sync::oneshot::Sender<Result<(), String>>,
) {
    match rx.recv().await.expect("应收到发送命令") {
        IcaCommand::SendNoticerMessage { payload, result_tx } => (payload, result_tx),
        _ => panic!("只应收到 Noticer 发送命令"),
    }
}

async fn read_sse_event(response: &mut reqwest::Response, buffer: &mut String) -> Option<Value> {
    loop {
        if let Some(position) = buffer.find("\n\n") {
            let frame = buffer[..position].to_string();
            buffer.drain(..position + 2);
            let data = frame
                .lines()
                .find_map(|line| line.strip_prefix("data:"))
                .map(str::trim)
                .expect("SSE 帧应包含 data");
            return Some(serde_json::from_str(data).unwrap());
        }
        match response.chunk().await {
            Ok(Some(bytes)) => buffer.push_str(&String::from_utf8_lossy(&bytes)),
            Ok(None) => return None,
            Err(error) => panic!("读取 SSE 失败: {error}"),
        }
    }
}

#[test]
fn token_is_account_and_room_directory_gates_send() {
    let mut alpha = spec(1, "alpha", "secret-token-alpha");
    alpha.rooms.push(("warn", -100));
    alpha.directory.push(-100);
    let mut beta = spec(2, "beta", "secret-token-beta");
    beta.rooms.push(("notice", -200));
    beta.directory.push(-200);
    let mut server = TestServer::start(vec![alpha, beta], |_| {});
    let client = server.client.clone();
    let base = format!("http://127.0.0.1:{}", server.port);
    let mut receivers = std::mem::take(&mut server.receivers);
    let gateway = Arc::clone(&server.gateway);
    let status = server.runtime.block_on(async {
        // 未带/错误令牌统一 401，并带 WWW-Authenticate: Bearer 与结构化错误体。
        let (code, headers, body) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send"),
            None,
            None,
            Some(&json!({"room": "warn", "message": "hi"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::UNAUTHORIZED);
        assert_eq!(headers.get("www-authenticate").unwrap(), "Bearer");
        assert_eq!(body["status"], "error");
        assert_eq!(body["error"]["code"], "unauthorized");
        assert!(body["request_id"].as_str().is_some_and(|id| !id.is_empty()));
        let (code, _, _) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send"),
            Some("wrong"),
            None,
            Some(&json!({"room": "warn", "message": "hi"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::UNAUTHORIZED);

        // 未鉴权/未同步完目录前为 client_not_ready；B 账号就绪不影响 A 账号判定。
        gateway.reset_connection(1, false);
        let (code, _, body) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send"),
            Some("secret-token-alpha"),
            None,
            Some(&json!({"room": "warn", "message": "hi"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "client_not_ready");
        mark_ready(&gateway, 1, 1001, &[-100]);

        // A 账号命名房间与直发都只进入 A 的命令通道。
        let request = {
            let client = client.clone();
            let url = format!("{base}/v1/send");
            tokio::spawn(async move {
                http_json(
                    &client,
                    reqwest::Method::POST,
                    &url,
                    Some("secret-token-alpha"),
                    None,
                    Some(&json!({"room": "warn", "message": "hello"})),
                )
                .await
            })
        };
        let (payload, result_tx) = receive_send(receivers.get_mut(&1).unwrap()).await;
        assert_eq!((payload.room_id, payload.content.as_str()), (-100, "hello"));
        result_tx.send(Ok(())).unwrap();
        let (code, _, body) = request.await.unwrap();
        assert_eq!(code, reqwest::StatusCode::OK);
        assert_eq!(body["status"], "ok");
        assert_eq!(body["room"], "warn");
        assert!(body["request_id"].as_str().is_some());
        assert!(!body.to_string().contains("secret-token-alpha"));

        // 直发只接受该账号目录内的 room_id。
        let request = {
            let client = client.clone();
            let url = format!("{base}/v1/send/direct");
            tokio::spawn(async move {
                http_json(
                    &client,
                    reqwest::Method::POST,
                    &url,
                    Some("secret-token-alpha"),
                    None,
                    Some(&json!({"room_id": -100, "message": "direct"})),
                )
                .await
            })
        };
        let (payload, result_tx) = receive_send(receivers.get_mut(&1).unwrap()).await;
        assert_eq!(payload.room_id, -100);
        result_tx.send(Ok(())).unwrap();
        let (code, _, body) = request.await.unwrap();
        assert_eq!(code, reqwest::StatusCode::OK);
        assert_eq!(body["room_id"], -100);
        assert!(body.get("room").is_none());

        let (code, _, body) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send/direct"),
            Some("secret-token-alpha"),
            None,
            Some(&json!({"room_id": -999, "message": "missing"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "room_not_found");

        // 跨账号：A 令牌看不到 B 的命名房间，也直发不到 B 的目录房间。
        let (code, _, body) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send"),
            Some("secret-token-alpha"),
            None,
            Some(&json!({"room": "notice", "message": "cross"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "unknown_room");
        let (code, _, body) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send/direct"),
            Some("secret-token-alpha"),
            None,
            Some(&json!({"room_id": -200, "message": "cross"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "room_not_found");
        assert!(receivers.get_mut(&1).unwrap().try_recv().is_err());

        // 状态与配置只展示当前令牌账号的视图，且不泄漏任一令牌。
        let (code, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/status"),
            Some("secret-token-alpha"),
            None,
            None,
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::OK);
        assert!(body["rooms"].get("warn").is_some());
        assert!(body["rooms"].get("notice").is_none());
        assert_eq!(body["account"]["uin"], 1001);
        assert_eq!(body["account"]["ready"], true);
        let rendered = body.to_string();
        assert!(
            !rendered.contains("secret-token-alpha") && !rendered.contains("secret-token-beta")
        );

        let (code, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/config"),
            Some("secret-token-beta"),
            None,
            None,
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::OK);
        assert!(body["rooms"].get("notice").is_some());
        assert!(body["rooms"].get("warn").is_none());
        assert_eq!(body["security"]["tokens_exposed"], false);
        let rendered = body.to_string();
        assert!(
            !rendered.contains("secret-token-alpha") && !rendered.contains("secret-token-beta")
        );
        let (code, _, _) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/status"),
            None,
            None,
            None,
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::UNAUTHORIZED);

        // /health 与 /ready 免鉴权，只给出汇总布尔值。
        let (code, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/health"),
            None,
            None,
            None,
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::OK);
        assert_eq!(body["status"], "running");
        assert_eq!(body["client_ready"], true);
        let (code, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/ready"),
            None,
            None,
            None,
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::OK);
        assert_eq!(body["status"], "ready");
        let doc = client
            .get(format!("{base}/"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(doc.contains("/v1/ask"));
        reqwest::StatusCode::OK
    });
    assert_eq!(status, reqwest::StatusCode::OK);
}

#[test]
fn per_account_queue_overload_isolation_and_idempotency() {
    let mut alpha = spec(1, "alpha", "token-a");
    alpha.rooms.push(("warn", -100));
    alpha.directory.push(-100);
    let mut beta = spec(2, "beta", "token-b");
    beta.rooms.push(("notice", -200));
    beta.directory.push(-200);
    let mut server = TestServer::start(vec![alpha, beta], |noticer| {
        noticer.queue_capacity = 1;
        noticer.send_timeout_seconds = 2.0;
    });
    let client = server.client.clone();
    let base = format!("http://127.0.0.1:{}", server.port);
    let mut receivers = std::mem::take(&mut server.receivers);
    server.runtime.block_on(async {
        // A1 在 worker 中阻塞（不回执）；A2 占满队列；A3 立即 503，不阻塞事件循环。
        let first = {
            let client = client.clone();
            let url = format!("{base}/v1/send");
            tokio::spawn(async move {
                http_json(
                    &client,
                    reqwest::Method::POST,
                    &url,
                    Some("token-a"),
                    None,
                    Some(&json!({"room": "warn", "message": "first"})),
                )
                .await
            })
        };
        let (first_payload, first_reply) = receive_send(receivers.get_mut(&1).unwrap()).await;
        assert_eq!(first_payload.content, "first");
        let second = {
            let client = client.clone();
            let url = format!("{base}/v1/send");
            tokio::spawn(async move {
                http_json(
                    &client,
                    reqwest::Method::POST,
                    &url,
                    Some("token-a"),
                    None,
                    Some(&json!({"room": "warn", "message": "second"})),
                )
                .await
            })
        };
        // 等待第二条进入队列（容量 1）后再打第三条。
        tokio::time::sleep(Duration::from_millis(80)).await;
        let (code, headers, body) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send"),
            Some("token-a"),
            None,
            Some(&json!({"room": "warn", "message": "overflow"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "queue_unavailable");
        assert_eq!(headers.get("retry-after").unwrap(), "1");

        // B 账号有独立队列：在 A 过载时仍可正常发送。
        let b_request = {
            let client = client.clone();
            let url = format!("{base}/v1/send");
            tokio::spawn(async move {
                http_json(
                    &client,
                    reqwest::Method::POST,
                    &url,
                    Some("token-b"),
                    None,
                    Some(&json!({"room": "notice", "message": "b"})),
                )
                .await
            })
        };
        let (b_payload, b_reply) = receive_send(receivers.get_mut(&2).unwrap()).await;
        assert_eq!(b_payload.room_id, -200);
        b_reply.send(Ok(())).unwrap();
        let (code, _, body) = b_request.await.unwrap();
        assert_eq!(code, reqwest::StatusCode::OK);
        let b_request_id = body["request_id"].as_str().unwrap().to_string();

        // 释放 A1 后 A2 才开始，保持同账号顺序。
        first_reply.send(Ok(())).unwrap();
        let (code, _, _) = first.await.unwrap();
        assert_eq!(code, reqwest::StatusCode::OK);
        let (second_payload, second_reply) = receive_send(receivers.get_mut(&1).unwrap()).await;
        assert_eq!(second_payload.content, "second");
        second_reply.send(Ok(())).unwrap();
        let (code, _, _) = second.await.unwrap();
        assert_eq!(code, reqwest::StatusCode::OK);

        // 幂等键：同键同内容复用结果和 request_id，不再提交第二条命令。
        let idem_request = {
            let client = client.clone();
            let url = format!("{base}/v1/send");
            tokio::spawn(async move {
                http_json(
                    &client,
                    reqwest::Method::POST,
                    &url,
                    Some("token-b"),
                    Some("idem-1"),
                    Some(&json!({"room": "notice", "message": "same"})),
                )
                .await
            })
        };
        let (idem_payload, idem_reply) = receive_send(receivers.get_mut(&2).unwrap()).await;
        assert_eq!(idem_payload.content, "same");
        idem_reply.send(Ok(())).unwrap();
        let (code, _, first_body) = idem_request.await.unwrap();
        assert_eq!(code, reqwest::StatusCode::OK);
        let first_id = first_body["request_id"].as_str().unwrap().to_string();
        assert_ne!(first_id, b_request_id);
        let (code, _, repeated) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send"),
            Some("token-b"),
            Some("idem-1"),
            Some(&json!({"room": "notice", "message": "same"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::OK);
        assert_eq!(repeated["request_id"], first_id);
        assert!(receivers.get_mut(&2).unwrap().try_recv().is_err());
        let (code, _, body) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/send"),
            Some("token-b"),
            Some("idem-1"),
            Some(&json!({"room": "notice", "message": "different"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "idempotency_conflict");
        assert!(receivers.get_mut(&2).unwrap().try_recv().is_err());
    });
}

#[test]
fn timeout_is_outcome_unknown_without_resend_and_explicit_failure_retries() {
    let mut account = spec(1, "main", "token-main");
    account.rooms.push(("notice", -300));
    account.directory.push(-300);
    let mut server = TestServer::start(vec![account], |noticer| {
        noticer.send_timeout_seconds = 1.0;
        noticer.retry_attempts = 2;
        noticer.retry_delay_seconds = 0.0;
    });
    let client = server.client.clone();
    let base = format!("http://127.0.0.1:{}", server.port);
    let mut receivers = std::mem::take(&mut server.receivers);
    server.runtime.block_on(async {
        // 明确失败（Bridge 返回 Err）会重试，第二次成功。
        let request = {
            let client = client.clone();
            let url = format!("{base}/v1/send");
            tokio::spawn(async move {
                http_json(
                    &client,
                    reqwest::Method::POST,
                    &url,
                    Some("token-main"),
                    None,
                    Some(&json!({"room": "notice", "message": "retry"})),
                )
                .await
            })
        };
        let (first, first_reply) = receive_send(receivers.get_mut(&1).unwrap()).await;
        assert_eq!(first.content, "retry");
        first_reply.send(Err("explicit".to_string())).unwrap();
        let (second, second_reply) = receive_send(receivers.get_mut(&1).unwrap()).await;
        assert_eq!(second.content, "retry");
        second_reply.send(Ok(())).unwrap();
        let (code, _, _) = request.await.unwrap();
        assert_eq!(code, reqwest::StatusCode::OK);

        // 超时返回 504 outcome_unknown，即使 retry_attempts=2 也不重发。
        let started = Instant::now();
        let request = {
            let client = client.clone();
            let url = format!("{base}/v1/send");
            tokio::spawn(async move {
                http_json(
                    &client,
                    reqwest::Method::POST,
                    &url,
                    Some("token-main"),
                    None,
                    Some(&json!({"room": "notice", "message": "timeout"})),
                )
                .await
            })
        };
        let (payload, _hold_reply) = receive_send(receivers.get_mut(&1).unwrap()).await;
        assert_eq!(payload.content, "timeout");
        let (code, _, body) = request.await.unwrap();
        assert_eq!(code, reqwest::StatusCode::GATEWAY_TIMEOUT);
        assert_eq!(body["error"]["code"], "outcome_unknown");
        assert!(started.elapsed() >= Duration::from_millis(900));
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert!(
            receivers.get_mut(&1).unwrap().try_recv().is_err(),
            "超时结果未知时不能自动重发"
        );
    });
}

#[test]
fn ask_sse_matches_group_and_private_replies_and_is_account_isolated() {
    let mut alpha = spec(1, "alpha", "token-ask");
    alpha.uin = 10001;
    alpha.rooms = vec![
        ("group", -100),
        ("group2", -101),
        ("group3", -102),
        ("dm", 1234),
    ];
    alpha.directory = vec![-100, -101, -102, 1234];
    let mut beta = spec(2, "beta", "token-other");
    beta.ready = false;
    let mut server = TestServer::start(vec![alpha, beta], |_| {});
    let client = server.client.clone();
    let base = format!("http://127.0.0.1:{}", server.port);
    let gateway = Arc::clone(&server.gateway);
    let mut rx = server.receivers.remove(&1).unwrap();
    server.runtime.block_on(async {
        // 自动回执所有 ask 发送命令，使接口可以专注于待答状态机。
        let responder = tokio::spawn(async move {
            while let Some(command) = rx.recv().await {
                if let IcaCommand::SendNoticerMessage { result_tx, .. } = command {
                    let _ = result_tx.send(Ok(()));
                }
            }
        });

        let (code, _, created) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/ask"),
            Some("token-ask"),
            None,
            Some(&json!({
                "room": "group",
                "message": "请回答",
                "responders": [2002],
                "timeout_seconds": 5
            })),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::OK, "{created}");
        let ask_id = created["ask_id"].as_str().unwrap().to_string();
        assert_eq!(created["room"], "group");

        // 其他账号令牌查询/订阅同一 ask 按不存在处理。
        let (code, _, _) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/v1/asks/{ask_id}"),
            Some("token-other"),
            None,
            None,
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::NOT_FOUND);

        // 同账号同房间第二个未决 ask 409。
        let (code, _, conflict) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/ask"),
            Some("token-ask"),
            None,
            Some(&json!({"room": "group", "message": "again"})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::CONFLICT);
        assert_eq!(conflict["error"]["code"], "ask_pending");

        let mut sse = client
            .get(format!("{base}/v1/asks/{ask_id}/events"))
            .bearer_auth("token-ask")
            .send()
            .await
            .unwrap();
        assert_eq!(sse.status(), reqwest::StatusCode::OK);
        assert!(
            sse.headers()
                .get("content-type")
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/event-stream")
        );
        let mut buffer = String::new();
        let initial = read_sse_event(&mut sse, &mut buffer).await.unwrap();
        assert_eq!(initial["ask_id"], ask_id);
        assert_eq!(initial["state"], "pending");
        assert!(
            initial["expires_at"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
        );
        assert!(initial.get("answer").is_none());

        let peer =
            |msg_id: &str, content: &str, reply_to: Option<&str>, flags: (bool, bool, bool)| {
                InboundMessage {
                    account: 1,
                    generation: 0,
                    msg_id: msg_id.to_string(),
                    room_id: -100,
                    sender_id: 2002,
                    sender_name: "回答者".to_string(),
                    content: content.to_string(),
                    reply: reply_to.map(|id| InboundReply {
                        msg_id: id.to_string(),
                        content: "引用".to_string(),
                        sender_name: "bot".to_string(),
                    }),
                    recalled: flags.0,
                    hidden: flags.1,
                    system: flags.2,
                }
            };
        // 未绑定回显前的对端回复不算。
        gateway.publish_inbound(peer(
            "early",
            "抢先",
            Some("ask-msg"),
            (false, false, false),
        ));
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (_, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/v1/asks/{ask_id}"),
            Some("token-ask"),
            None,
            None,
        )
        .await;
        assert_eq!(body["state"], "pending");

        // 机器人自发回显绑定本次提问远端 msg_id。
        gateway.publish_inbound(InboundMessage {
            account: 1,
            generation: 0,
            msg_id: "ask-msg".to_string(),
            room_id: -100,
            sender_id: 10001,
            sender_name: "bot".to_string(),
            content: "请回答".to_string(),
            reply: None,
            recalled: false,
            hidden: false,
            system: false,
        });
        tokio::time::sleep(Duration::from_millis(50)).await;

        // 白名单外、引用错误、系统/撤回/隐藏消息都不能定案。
        for invalid in [
            InboundMessage {
                sender_id: 3003,
                ..peer("wrong-user", "x", Some("ask-msg"), (false, false, false))
            },
            peer("wrong-reply", "x", Some("other"), (false, false, false)),
            peer("system", "x", Some("ask-msg"), (false, false, true)),
            peer("recalled", "x", Some("ask-msg"), (true, false, false)),
            peer("hidden", "x", Some("ask-msg"), (false, true, false)),
        ] {
            gateway.publish_inbound(invalid);
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
        let (_, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/v1/asks/{ask_id}"),
            Some("token-ask"),
            None,
            None,
        )
        .await;
        assert_eq!(body["state"], "pending");

        // 首个有效回复定案并推完整 answered 快照，终态后 SSE 关闭。
        gateway.publish_inbound(peer(
            "reply-1",
            "最终答案",
            Some("ask-msg"),
            (false, false, false),
        ));
        let answered = read_sse_event(&mut sse, &mut buffer).await.unwrap();
        assert_eq!(answered["ask_id"], ask_id);
        assert_eq!(answered["state"], "answered");
        assert_eq!(answered["answer"]["text"], "最终答案");
        assert_eq!(answered["answer"]["sender_id"], 2002);
        assert_eq!(answered["answer"]["sender_name"], "回答者");
        assert_eq!(answered["answer"]["room_id"], -100);
        assert_eq!(answered["answer"]["message_id"], "reply-1");
        assert!(answered["answer"]["answered_at"].as_str().is_some());
        assert!(read_sse_event(&mut sse, &mut buffer).await.is_none());
        assert!(buffer.is_empty());

        // 后续回复忽略；已 answered 后重连立即收终态再关流。
        gateway.publish_inbound(peer(
            "reply-2",
            "later",
            Some("ask-msg"),
            (false, false, false),
        ));
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (_, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/v1/asks/{ask_id}"),
            Some("token-ask"),
            None,
            None,
        )
        .await;
        assert_eq!(body["answer"]["text"], "最终答案");
        let mut reconnect = client
            .get(format!("{base}/v1/asks/{ask_id}/events"))
            .bearer_auth("token-ask")
            .send()
            .await
            .unwrap();
        let mut reconnect_buffer = String::new();
        let terminal = read_sse_event(&mut reconnect, &mut reconnect_buffer)
            .await
            .unwrap();
        assert_eq!(terminal["state"], "answered");
        assert_eq!(terminal["answer"]["message_id"], "reply-1");
        assert!(
            read_sse_event(&mut reconnect, &mut reconnect_buffer)
                .await
                .is_none()
        );

        // 取消：POST cancel 返回 cancelled 快照并唤醒 SSE 关闭。
        let (_, _, created) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/ask"),
            Some("token-ask"),
            None,
            Some(&json!({"room": "group2", "message": "cancel me", "timeout_seconds": 10})),
        )
        .await;
        let cancel_id = created["ask_id"].as_str().unwrap().to_string();
        let mut waiting = client
            .get(format!("{base}/v1/asks/{cancel_id}/events"))
            .bearer_auth("token-ask")
            .send()
            .await
            .unwrap();
        let mut waiting_buffer = String::new();
        let pending = read_sse_event(&mut waiting, &mut waiting_buffer)
            .await
            .unwrap();
        assert_eq!(pending["state"], "pending");
        let (code, _, cancelled) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/asks/{cancel_id}/cancel"),
            Some("token-ask"),
            None,
            None,
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::OK);
        assert_eq!(cancelled["state"], "cancelled");
        assert_eq!(cancelled["status"], "ok");
        let event = read_sse_event(&mut waiting, &mut waiting_buffer)
            .await
            .unwrap();
        assert_eq!(event["state"], "cancelled");
        assert!(
            read_sse_event(&mut waiting, &mut waiting_buffer)
                .await
                .is_none()
        );

        // TTL：到期转 expired，之后的回复丢弃。
        let (_, _, created) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/ask"),
            Some("token-ask"),
            None,
            Some(&json!({"room": "group3", "message": "expire", "timeout_seconds": 0.3})),
        )
        .await;
        let ttl_id = created["ask_id"].as_str().unwrap().to_string();
        tokio::time::sleep(Duration::from_millis(650)).await;
        let (_, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/v1/asks/{ttl_id}"),
            Some("token-ask"),
            None,
            None,
        )
        .await;
        assert_eq!(body["state"], "expired");
        gateway.publish_inbound(InboundMessage {
            msg_id: "late".to_string(),
            ..peer("late", "迟到的回复", Some("ask-msg"), (false, false, false))
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let (_, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/v1/asks/{ttl_id}"),
            Some("token-ask"),
            None,
            None,
        )
        .await;
        assert_eq!(body["state"], "expired");

        // 私聊：机器人回显绑定后，对端（非自己 uin）下一条消息定案，无需 reply 引用。
        let (code, _, created) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/ask/direct"),
            Some("token-ask"),
            None,
            Some(&json!({"room_id": 1234, "message": "私聊问题", "timeout_seconds": 5})),
        )
        .await;
        assert_eq!(code, reqwest::StatusCode::OK, "{created}");
        let dm_id = created["ask_id"].as_str().unwrap().to_string();
        gateway.publish_inbound(InboundMessage {
            account: 1,
            generation: 0,
            msg_id: "dm-ask".to_string(),
            room_id: 1234,
            sender_id: 10001,
            sender_name: "bot".to_string(),
            content: "私聊问题".to_string(),
            reply: None,
            recalled: false,
            hidden: false,
            system: false,
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        gateway.publish_inbound(InboundMessage {
            account: 1,
            generation: 0,
            msg_id: "dm-reply".to_string(),
            room_id: 1234,
            sender_id: 2002,
            sender_name: "朋友".to_string(),
            content: "私聊答案".to_string(),
            reply: None,
            recalled: false,
            hidden: false,
            system: false,
        });
        tokio::time::sleep(Duration::from_millis(80)).await;
        let (_, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &format!("{base}/v1/asks/{dm_id}"),
            Some("token-ask"),
            None,
            None,
        )
        .await;
        assert_eq!(body["state"], "answered");
        assert_eq!(body["answer"]["text"], "私聊答案");
        assert_eq!(body["answer"]["room_id"], 1234);
        assert_eq!(body["answer"]["message_id"], "dm-reply");
        responder.abort();
    });
}

#[test]
fn config_or_port_failure_only_updates_status_and_never_blocks_startup() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let gateway = Gateway::new();
    // 两个启用账号共用同一令牌：独立校验失败只让 Noticer 停在 InvalidConfig。
    let mut cfg = IcaCfg::default();
    cfg.noticer.enabled = true;
    cfg.noticer.port = 0;
    for name in ["one", "two"] {
        cfg.bridges.push(IcaBridge {
            name: name.to_string(),
            url: "wss://example.invalid".to_string(),
            private_key: "00".repeat(32),
            enable: true,
            allow_protocol_mismatch: false,
            noticer: NoticerBridgeConfig {
                token: "duplicate".to_string(),
                allow_direct: true,
                rooms: BTreeMap::new(),
            },
        });
    }
    let connections = ["1", "2"]
        .into_iter()
        .zip(["one", "two"])
        .map(|(name, key)| Connection {
            name: name.to_string(),
            key: key.to_string(),
            label: key.to_string(),
            url: "wss://example.invalid".to_string(),
            private_key: "00".repeat(32),
            enable: true,
            allow_protocol_mismatch: false,
        })
        .collect::<Vec<_>>();
    let invalid = start(&runtime, &cfg, &connections, Arc::clone(&gateway));
    assert!(
        matches!(invalid.status(), NoticerStatus::InvalidConfig(message) if !message.contains("duplicate"))
    );
    drop(invalid);

    // 端口被占用：任务只进入 Failed 状态并正常返回，不 panic、不影响网关。
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    cfg.bridges.truncate(1);
    cfg.bridges[0].noticer.token = "valid-token".to_string();
    cfg.noticer.port = port;
    let connections = &connections[..1];
    let mut bind_failed = start(&runtime, &cfg, connections, Arc::clone(&gateway));
    let mut status = bind_failed.status();
    for _ in 0..200 {
        if matches!(status, NoticerStatus::Failed(_)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        status = bind_failed.status();
    }
    assert!(matches!(status, NoticerStatus::Failed(message) if message.contains("无法监听")));
    drop(occupied);
    gateway.register(1, "one".into());
    bind_failed.reload(Some(&runtime), &cfg, Arc::clone(&gateway));
    assert_eq!(wait_port(&bind_failed), port);
    bind_failed.stop();

    // 未启用时完全静默，不创建任务。
    cfg.noticer.enabled = false;
    let disabled = start(&runtime, &cfg, connections, gateway);
    assert_eq!(disabled.status(), NoticerStatus::Disabled);
}
