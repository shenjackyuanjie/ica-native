use super::*;
use crate::socketio_fixture::{
    accept_transport, ack_event, confirm_namespace, receive_text, send_text,
};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

fn bridge_for(listener: &TcpListener) -> BridgeConfig {
    BridgeConfig {
        name: "fixture".into(),
        url: format!("ws://{}", listener.local_addr().unwrap()),
        private_key: "11".repeat(32), // 仅供回环测试使用
        enable: true,
        allow_protocol_mismatch: false,
    }
}

#[tokio::test]
async fn waits_for_namespace_and_bridge_auth_before_dispatching_command() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bridge = bridge_for(&listener);
    let (stop, stopped) = oneshot::channel();
    let (events, mut incoming) = mpsc::unbounded_channel();
    let (commands, rx) = mpsc::unbounded_channel();
    let client = run_bridge(stopped, &bridge, events, rx);
    let server = async {
        let mut peer = accept_transport(&listener).await;
        assert_eq!(incoming.recv().await.unwrap().name(), "socketConnecting");
        assert!(
            timeout(Duration::from_millis(100), incoming.recv())
                .await
                .is_err()
        );
        confirm_namespace(&mut peer).await;
        assert_eq!(incoming.recv().await.unwrap().name(), "socketConnected");

        commands.send(IcaCommand::FetchMessages(-7)).unwrap();
        assert!(
            timeout(Duration::from_millis(100), receive_text(&mut peer))
                .await
                .is_err()
        );
        send_text(&mut peer, format!(r#"42["requireAuth","0102",{{"version":"fixture","protocolVersion":"{ICA_PROTOCOL_VERSION}"}}]"#)).await;
        let auth = receive_text(&mut peer).await;
        let fields: JsonValue = serde_json::from_str(auth.strip_prefix("42").unwrap()).unwrap();
        assert_eq!(fields[0], "auth");
        assert_eq!(fields[2], "main");
        // 旧 Bridge 可用 message 报告业务鉴权结果；它不是 namespace 确认。
        send_text(&mut peer, r#"42["message","authSucceed"]"#).await;
        ack_event(&mut peer, json!(["fetchMessages", -7, {}]), json!([[]])).await;
        loop {
            let event = incoming.recv().await.unwrap();
            if event.name() == "setMessages" {
                assert_eq!(event.payload()[0]["roomId"], -7);
                break;
            }
        }
        stop.send(()).unwrap();
        assert_eq!(receive_text(&mut peer).await, "41");
    };
    let (done, ()) = timeout(Duration::from_secs(5), async {
        tokio::join!(client, server)
    })
    .await
    .unwrap();
    done.unwrap();
}

#[tokio::test]
async fn pre_auth_disconnect_uses_existing_retry_budget() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bridge = bridge_for(&listener);
    let (stop, stopped) = oneshot::channel();
    let (events, mut incoming) = mpsc::unbounded_channel();
    let (_commands, rx) = mpsc::unbounded_channel();
    let client = run_bridge(stopped, &bridge, events, rx);
    let server = async {
        let mut peer = accept_transport(&listener).await;
        confirm_namespace(&mut peer).await;
        assert_eq!(incoming.recv().await.unwrap().name(), "socketConnecting");
        assert_eq!(incoming.recv().await.unwrap().name(), "socketConnected");

        // 普通同名事件不能触发重连，也不能阻止紧随其后的普通推送。
        send_text(&mut peer, r#"42["disconnect"]"#).await;
        send_text(&mut peer, r#"42["setOnline",{"marker":"fixture"}]"#).await;
        let pushed = incoming.recv().await.unwrap();
        assert_eq!(pushed.name(), "setOnline");
        assert_eq!(pushed.bridge_key, "fixture");
        assert_eq!(pushed.payload(), &json!([{"marker": "fixture"}]));
        assert!(
            timeout(Duration::from_millis(100), incoming.recv())
                .await
                .is_err()
        );

        send_text(&mut peer, "1").await;
        assert_eq!(incoming.recv().await.unwrap().name(), "socketConnectFailed");
        assert_eq!(
            incoming.recv().await.unwrap().name(),
            "socketRetryScheduled"
        );
        let next = incoming.recv().await.unwrap();
        assert_eq!(next.name(), "socketReconnecting");
        assert_eq!(next.payload()["attempt"], 1);
        stop.send(()).unwrap();
    };
    let (done, ()) = timeout(Duration::from_secs(5), async {
        tokio::join!(client, server)
    })
    .await
    .unwrap();
    done.unwrap();
}

#[tokio::test]
async fn rapid_disconnects_after_auth_keep_increasing_the_retry_delay() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bridge = bridge_for(&listener);
    let (stop, stopped) = oneshot::channel();
    let (events, mut incoming) = mpsc::unbounded_channel();
    let (_commands, rx) = mpsc::unbounded_channel();
    let client = run_bridge(stopped, &bridge, events, rx);
    let server = async {
        for (delay, kind) in [(1, "socketConnecting"), (2, "socketReconnecting")] {
            let mut peer = accept_transport(&listener).await;
            confirm_namespace(&mut peer).await;
            assert_eq!(incoming.recv().await.unwrap().name(), kind);
            assert_eq!(incoming.recv().await.unwrap().name(), "socketConnected");
            send_text(&mut peer, r#"42["message","authSucceed"]"#).await;
            assert_eq!(incoming.recv().await.unwrap().name(), "message");
            send_text(&mut peer, "41").await;
            assert_eq!(incoming.recv().await.unwrap().name(), "socketDisconnected");
            let retry = incoming.recv().await.unwrap();
            assert_eq!(retry.name(), "socketRetryScheduled");
            let message = retry.payload()["message"].as_str().unwrap();
            assert!(message.starts_with(&format!("{delay} 秒后")), "{message}");
        }
        stop.send(()).unwrap();
    };
    let (done, ()) = timeout(Duration::from_secs(6), async {
        tokio::join!(client, server)
    })
    .await
    .unwrap();
    done.unwrap();
}

#[tokio::test]
async fn compact_history_reads_a_small_page_without_replaying_the_full_fetch() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bridge = bridge_for(&listener);
    let (stop, stopped) = oneshot::channel();
    let (events, mut incoming) = mpsc::unbounded_channel();
    let (commands, rx) = mpsc::unbounded_channel();
    let client = run_bridge(stopped, &bridge, events, rx);
    let server = async {
        let mut peer = crate::socketio_fixture::accept_socket(&listener).await;
        send_text(&mut peer, r#"42["message","authSucceed"]"#).await;
        commands
            .send(IcaCommand::FetchRecentCompact {
                room_id: 88,
                request_id: 15,
            })
            .unwrap();
        ack_event(
            &mut peer,
            json!(["resolveUnreadTargetMessageId", 88, 1]),
            json!(["synthetic-anchor"]),
        )
        .await;
        let messages = json!([{"_id":"synthetic-anchor", "content":"synthetic history"}]);
        ack_event(
            &mut peer,
            json!(["fetchMessagesAround", 88, "synthetic-anchor", 0, 0]),
            json!([messages]),
        )
        .await;
        while let Some(event) = incoming.recv().await {
            if event.name() == "setMessages" {
                assert_eq!(event.payload()[0]["roomId"], 88);
                assert_eq!(event.payload()[0]["compact"], true);
                assert_eq!(event.payload()[0]["compactRequest"], 15);
                assert_eq!(event.payload()[0]["messages"], messages);
                break;
            }
        }
        for (request_id, anchor) in [(16, None), (17, Some("synthetic-anchor"))] {
            commands
                .send(IcaCommand::FetchRecentCompact {
                    room_id: 88,
                    request_id,
                })
                .unwrap();
            ack_event(
                &mut peer,
                json!(["resolveUnreadTargetMessageId", 88, 1]),
                json!([anchor]),
            )
            .await;
            if let Some(anchor) = anchor {
                ack_event(
                    &mut peer,
                    json!(["fetchMessagesAround", 88, anchor, 0, 0]),
                    json!([[{"_id":"not-the-anchor"}]]),
                )
                .await;
            }
            let failed = incoming.recv().await.unwrap();
            assert_eq!(failed.name(), "commandFailed");
            assert_eq!(failed.payload()["kind"], "fetchRecentCompact");
            assert_eq!(failed.payload()["request"], request_id);
        }
        commands
            .send(IcaCommand::FetchOlderCompact {
                room_id: 88,
                before_id: "synthetic-anchor".into(),
                count: 5,
                request_id: 18,
            })
            .unwrap();
        ack_event(
            &mut peer,
            json!(["fetchMessagesAround", 88, "synthetic-anchor", 5, 0]),
            json!([[{"_id":"previous"}, {"_id":"synthetic-anchor"}]]),
        )
        .await;
        let older = incoming.recv().await.unwrap();
        assert_eq!(older.name(), "appendOlderMessages");
        assert_eq!(older.payload()[0]["request"], 18);
        assert_eq!(older.payload()[0]["messages"], json!([{"_id":"previous"}]));
        stop.send(()).unwrap();
    };
    let (done, ()) = timeout(Duration::from_secs(5), async {
        tokio::join!(client, server)
    })
    .await
    .unwrap();
    done.unwrap();
}
