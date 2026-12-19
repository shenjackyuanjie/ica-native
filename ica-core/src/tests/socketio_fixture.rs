use futures_util::{SinkExt, StreamExt};
use serde_json::Value as JsonValue;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

pub type Peer = WebSocketStream<TcpStream>;

pub async fn receive_text(peer: &mut Peer) -> String {
    peer.next()
        .await
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap()
        .to_string()
}

pub async fn send_text(peer: &mut Peer, text: impl Into<String>) {
    peer.send(Message::text(text.into())).await.unwrap();
}

pub async fn accept_transport(listener: &TcpListener) -> Peer {
    let (stream, _) = listener.accept().await.unwrap();
    let mut peer = accept_async(stream).await.unwrap();
    send_text(
        &mut peer,
        r#"0{"sid":"engine-fixture","upgrades":[],"pingInterval":10000,"pingTimeout":5000}"#,
    )
    .await;
    assert_eq!(receive_text(&mut peer).await, "3"); // 当前 fork 初始 Engine.IO Pong
    assert_eq!(receive_text(&mut peer).await, "40");
    peer
}

pub async fn confirm_namespace(peer: &mut Peer) {
    send_text(peer, r#"40{"sid":"namespace-fixture"}"#).await;
}

pub async fn accept_socket(listener: &TcpListener) -> Peer {
    let mut peer = accept_transport(listener).await;
    confirm_namespace(&mut peer).await;
    peer
}

pub async fn ack_event(peer: &mut Peer, expected: JsonValue, reply: JsonValue) {
    let frame = receive_text(peer).await;
    let (id, body) = frame.strip_prefix("42").unwrap().split_once('[').unwrap();
    assert!(id.parse::<u32>().is_ok(), "请求必须带 ACK ID");
    assert_eq!(
        serde_json::from_str::<JsonValue>(&format!("[{body}")).unwrap(),
        expected
    );
    send_text(peer, format!("43{id}{reply}")).await;
}
