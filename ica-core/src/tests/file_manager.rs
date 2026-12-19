use super::*;
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

type Peer = WebSocketStream<TcpStream>;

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

async fn accept_socket(listener: &TcpListener) -> Peer {
    let (stream, _) = listener.accept().await.unwrap();
    let mut peer = accept_async(stream).await.unwrap();
    send_text(
        &mut peer,
        r#"0{"sid":"engine-fixture","upgrades":[],"pingInterval":10000,"pingTimeout":5000}"#,
    )
    .await;
    assert_eq!(receive_text(&mut peer).await, "3"); // 当前 fork 初始 Engine.IO Pong
    assert_eq!(receive_text(&mut peer).await, "40");
    send_text(&mut peer, r#"40{"sid":"namespace-fixture"}"#).await;
    peer
}

async fn ack_event(peer: &mut Peer, expected: JsonValue, reply: JsonValue) {
    let frame = receive_text(peer).await;
    let (id, body) = frame.strip_prefix("42").unwrap().split_once('[').unwrap();
    assert!(id.parse::<u32>().is_ok(), "请求必须带 ACK ID");
    assert_eq!(
        serde_json::from_str::<JsonValue>(&format!("[{body}")).unwrap(),
        expected
    );
    send_text(peer, format!("43{id}{reply}")).await;
}

#[derive(Clone, Copy)]
enum Finish {
    Stat,
    TransportClose,
    AuthRejected,
}

async fn filemgr_round_trip(finish: Finish) -> (Result<(), String>, Option<BridgeEvent>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("ws://{}", listener.local_addr().unwrap());
    let server = async {
        let mut main = accept_socket(&listener).await;
        ack_event(
            &mut main,
            json!(["requestGfsToken", 7]),
            json!(["fixture-token"]),
        )
        .await;

        let mut file = accept_socket(&listener).await;
        send_text(&mut file, r#"42["requireAuth","fixture-challenge"]"#).await;
        assert_eq!(
            receive_text(&mut file).await,
            r#"42["auth","fixture-token","fileMgr"]"#
        );
        match finish {
            Finish::Stat => {
                send_text(&mut file, r#"42["authSucceed",7,{"group_name":"fixture"}]"#).await;
                ack_event(
                    &mut file,
                    json!(["stat", "fixture-file"]),
                    json!([{"name":"sample.txt"}]),
                )
                .await;
                assert_eq!(
                    receive_text(&mut file).await,
                    "41",
                    "操作后须主动关闭文件连接"
                );
            }
            Finish::TransportClose => {
                send_text(&mut file, "1").await; // 普通 Engine.IO 关闭
            }
            Finish::AuthRejected => {
                send_text(&mut file, r#"42["authFailed"]"#).await;
                assert_eq!(
                    receive_text(&mut file).await,
                    "41",
                    "鉴权拒绝后不得发送文件操作"
                );
            }
        }
        // 同一监听器留在原端口，捕捉 fork 断链后的立即重拨。
        assert!(
            timeout(Duration::from_millis(200), listener.accept())
                .await
                .is_err(),
            "一次性文件连接不得重拨"
        );
    };
    let client = async {
        let main = ClientBuilder::new(&address)
            .transport_type(TransportType::Websocket)
            .reconnect(false)
            .connect_confirmed(Duration::from_secs(2))
            .await
            .unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let result = call_file_manager(
            &main,
            &Some(tx),
            "fixture",
            &address,
            7,
            "stat".into(),
            vec![json!("fixture-file")],
            true,
        )
        .await;
        (result, rx.try_recv().ok())
    };
    let ((), result) = timeout(Duration::from_secs(5), async {
        tokio::join!(server, client)
    })
    .await
    .expect("合成文件连接未及时收尾");
    result
}

#[tokio::test]
async fn authorized_file_stat_delivers_ack_and_closes() {
    let (result, event) = filemgr_round_trip(Finish::Stat).await;
    result.unwrap();
    let event = event.unwrap();
    assert_eq!(event.name(), "fileManagerResponse");
    assert_eq!(
        event.payload(),
        &json!({"gin":7,"event":"stat","auth":[7,{"group_name":"fixture"}],"ack":[{"name":"sample.txt"}]})
    );
}

#[tokio::test]
async fn file_connection_does_not_redial_after_transport_close() {
    let (result, event) = filemgr_round_trip(Finish::TransportClose).await;
    assert_eq!(result.unwrap_err(), "fileMgr 鉴权完成前连接已断开");
    assert!(event.is_none());
}

#[tokio::test]
async fn rejected_file_authentication_closes_without_sending_operation() {
    let (result, event) = filemgr_round_trip(Finish::AuthRejected).await;
    assert_eq!(result.unwrap_err(), "fileMgr 鉴权失败");
    assert!(event.is_none());
}
