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
