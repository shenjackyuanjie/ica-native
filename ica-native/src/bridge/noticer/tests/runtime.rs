use super::*;
use crate::bridge::Bridge;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

fn simulated_config() -> (Bridge, Vec<mpsc::UnboundedReceiver<IcaCommand>>, IcaCfg) {
    let (bridge, commands) = Bridge::simulated(2);
    let mut cfg = IcaCfg::default();
    cfg.noticer.enabled = true;
    cfg.noticer.host = "127.0.0.1".into();
    cfg.noticer.port = 0;
    cfg.noticer.retry_attempts = 1;
    for (account, key, room) in [(1, "alpha", -11), (2, "beta", -22)] {
        bridge.gateway.set_key(account, key.to_owned());
        mark_ready(&bridge.gateway, account, 1000 + account as i64, &[room]);
        cfg.bridges.push(IcaBridge {
            name: key.into(),
            url: "wss://example.invalid".into(),
            private_key: "00".repeat(32),
            enable: true,
            allow_protocol_mismatch: false,
            noticer: NoticerBridgeConfig {
                token: format!("token-{key}"),
                allow_direct: true,
                rooms: BTreeMap::from([(
                    "notice".into(),
                    NoticerRoom {
                        room_id: room,
                        description: String::new(),
                    },
                )]),
            },
        });
    }
    (bridge, commands, cfg)
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(4))
        .build()
        .unwrap()
}

fn run(test: impl Future<Output = ()>) {
    let io = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    io.block_on(async {
        tokio::time::timeout(Duration::from_secs(8), test)
            .await
            .unwrap();
    });
}

async fn post_ask(client: &reqwest::Client, base: &str, token: &str) -> Value {
    let (status, _, body) = http_json(
        client,
        reqwest::Method::POST,
        &format!("{base}/v1/ask"),
        Some(token),
        None,
        Some(&json!({"room": "notice", "message": "模拟提问"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body
}

async fn open_keep_alive(port: u16) -> BufReader<TcpStream> {
    let mut stream = BufReader::new(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    stream
        .get_mut()
        .write_all(
            b"GET /status HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer token-alpha\r\n\r\n",
        )
        .await
        .unwrap();
    let mut line = String::new();
    stream.read_line(&mut line).await.unwrap();
    assert!(line.starts_with("HTTP/1.1 200 "));
    let mut length = None;
    loop {
        line.clear();
        assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.strip_prefix("content-length:") {
            length = Some(value.trim().parse().unwrap());
        }
    }
    stream
        .read_exact(&mut vec![0; length.unwrap()])
        .await
        .unwrap();
    stream
}

#[test]
fn reload_revokes_open_connections_and_cancels_old_work_before_reusing_port() {
    let (mut bridge, mut commands, mut cfg) = simulated_config();
    bridge.reload_noticer(&cfg);
    let port = wait_port(&bridge.noticer);
    let base = format!("http://127.0.0.1:{port}");
    let client = client();
    run(async {
        let mut keep_alive = open_keep_alive(port).await;
        let (body, ()) = tokio::join!(post_ask(&client, &base, "token-alpha"), async {
            let (_, ack) = receive_send(&mut commands[0]).await;
            ack.send(Ok(())).unwrap();
        });
        let ask_id = body["ask_id"].as_str().unwrap();
        let mut sse = client
            .get(format!("{base}/v1/asks/{ask_id}/events"))
            .bearer_auth("token-alpha")
            .send()
            .await
            .unwrap();
        assert_eq!(sse.status(), StatusCode::OK);
        assert_eq!(
            read_sse_event(&mut sse, &mut String::new()).await.unwrap()["state"],
            "pending"
        );

        bridge.test_noticer(1, "notice", -11).unwrap();
        let (_, in_flight) = receive_send(&mut commands[0]).await;
        bridge.test_noticer(1, "notice", -11).unwrap();
        assert_eq!(bridge.noticer_stats(1).queued, 1);

        // 快速停用和启用同一端口。重排配置不能把新令牌绑定到内部序号 2。
        cfg.noticer.port = port;
        cfg.noticer.enabled = false;
        bridge.reload_noticer(&cfg);
        assert_eq!(bridge.noticer_status(), NoticerStatus::Disabled);
        cfg.noticer.enabled = true;
        bridge.reload_noticer(&cfg);
        cfg.bridges[0].noticer.token = "rotated-token".into();
        cfg.bridges.swap(0, 1);
        bridge.reload_noticer(&cfg);
        assert_eq!(wait_port(&bridge.noticer), port);

        // 使用原始 TCP 连接，不能靠 HTTP 客户端自动重建连接掩盖旧连接仍然存活。
        match keep_alive.read(&mut [0; 1]).await {
            Ok(0) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
                ) => {}
            result => panic!("旧 keep-alive 未正常关闭: {result:?}"),
        }
        let end = tokio::time::timeout(Duration::from_secs(1), sse.chunk())
            .await
            .unwrap();
        assert!(!matches!(end, Ok(Some(_))));
        assert!(in_flight.send(Err("模拟下游错误".into())).is_err());
        assert!(commands[0].try_recv().is_err(), "旧队列不能重新投递");

        let status = format!("{base}/status");
        let (code, _, _) = http_json(
            &client,
            reqwest::Method::GET,
            &status,
            Some("token-alpha"),
            None,
            None,
        )
        .await;
        assert_eq!(code, StatusCode::UNAUTHORIZED);
        let (code, _, body) = http_json(
            &client,
            reqwest::Method::GET,
            &status,
            Some("rotated-token"),
            None,
            None,
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(body["account"]["uin"], 1001);
        assert_eq!(bridge.noticer_stats(1).pending_asks, 0);

        cfg.noticer.enabled = false;
        bridge.reload_noticer(&cfg);
        assert!(bridge.test_noticer(1, "notice", -11).is_err());
        loop {
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
}

#[test]
fn named_test_notification_and_delivery_stats_are_account_isolated() {
    let (mut bridge, mut commands, mut cfg) = simulated_config();
    cfg.bridges[1].noticer.allow_direct = false;
    bridge.reload_noticer(&cfg);
    let port = wait_port(&bridge.noticer);
    let base = format!("http://127.0.0.1:{port}");
    let client = client();
    run(async {
        for endpoint in ["/v1/send/direct", "/v1/ask/direct"] {
            let (status, _, body) = http_json(
                &client,
                reqwest::Method::POST,
                &format!("{base}{endpoint}"),
                Some("token-beta"),
                None,
                Some(&json!({"room_id": -22, "message": "不能直发"})),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert_eq!(body["error"]["code"], "direct_disabled");
        }
        assert!(commands[1].try_recv().is_err());
        assert!(bridge.test_noticer(1, "notice", -22).is_err());
        assert!(bridge.test_noticer(1, "not-saved", -11).is_err());
        assert!(commands[0].try_recv().is_err());
        assert!(bridge.noticer_stats(1).ready);
        assert!(!bridge.noticer_stats(3).ready);

        bridge.test_noticer(1, "notice", -11).unwrap();
        let (payload, result) = receive_send(&mut commands[0]).await;
        assert_eq!(
            (payload.room_id, payload.content.as_str()),
            (-11, "Noticer 测试通知")
        );
        result
            .send(Err("不能出现在统计中的模拟内容".into()))
            .unwrap();

        let (ask, ()) = tokio::join!(post_ask(&client, &base, "token-beta"), async {
            let (payload, result) = receive_send(&mut commands[1]).await;
            assert_eq!(payload.room_id, -22);
            result.send(Ok(())).unwrap();
        });
        loop {
            if bridge.noticer_stats(1).failed == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let alpha = bridge.noticer_stats(1);
        assert_eq!((alpha.sent, alpha.pending_asks), (0, 0));
        assert_eq!(alpha.last_error.as_deref(), Some("send_failed"));
        let beta = bridge.noticer_stats(2);
        assert_eq!((beta.sent, beta.failed, beta.pending_asks), (1, 0, 1));

        let ask_id = ask["ask_id"].as_str().unwrap();
        let (status, _, _) = http_json(
            &client,
            reqwest::Method::POST,
            &format!("{base}/v1/asks/{ask_id}/cancel"),
            Some("token-beta"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(bridge.noticer_stats(2).pending_asks, 0);
    });
}
