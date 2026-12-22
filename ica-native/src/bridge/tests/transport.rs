//! 虚拟连接主动报告断开，并故意保留旧回调和未消费命令。

use super::*;
use serde_json::Value;
use std::time::Duration;

#[tokio::test(start_paused = true)]
async fn supervisor_backs_off_across_generations_and_stops_after_exhaustion() {
    use tokio::time::{sleep, timeout};

    let (out, mut events) = mpsc::unbounded_channel();
    let (handles, _published) = mpsc::unbounded_channel();
    let (_shutdown, stop) = oneshot::channel();
    let start = Instant::now();
    let mut starts = Vec::new();
    let supervisor = supervise_with("1", stop, out, handles, |_, tx, _| {
        starts.push(start.elapsed().as_secs());
        let attempt = starts.len();
        async move {
            let emit = |name, payload| {
                tx.send(BridgeEvent::from_protocol("1", name, payload))
                    .unwrap();
            };
            emit("socketConnecting", Value::Null);
            if attempt == 4 {
                emit("socketConnectFailed", Value::Null);
            } else {
                emit("message", serde_json::json!(["authSucceed"]));
                if attempt == 3 {
                    sleep(Duration::from_secs(11)).await;
                }
                emit("socketDisconnected", Value::Null);
            }
            // 协议自己的计时器不得在断线后再次轮询，不应转发它排在断线后的重试通知。
            emit("socketRetryScheduled", Value::Null);
            std::future::pending().await
        }
    });
    timeout(Duration::from_secs(50), supervisor)
        .await
        .expect("重试次数耗尽后监督器必须退出");
    assert_eq!(starts, [0, 1, 3, 15, 17, 21, 29, 45]);
    let events: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(events.last().unwrap().name(), "socketReconnectExhausted");
    assert_eq!(
        events
            .iter()
            .filter(|e| e.name() == "socketRetryScheduled")
            .count(),
        7
    );
}

#[tokio::test]
async fn connection_generation_stops_after_rejection_and_discards_stale_handles_on_reconnect() {
    // 鉴权失败后的主动断开不能让旧任务自动重连；拒绝后只发布一条鉴权失败事件。
    let (out, mut events) = mpsc::unbounded_channel();
    let (handles, _published) = mpsc::unbounded_channel();
    let (_shutdown, mut stop) = oneshot::channel();
    let retry = generation("1", &mut stop, &out, &handles, |_, tx, _| async move {
        for name in ["authFailed", "socketDisconnected"] {
            tx.send(BridgeEvent::from_protocol("1", name, Value::Null))
                .unwrap();
        }
        std::future::pending().await
    })
    .await;
    assert!(matches!(retry, End::Stop));
    assert_eq!(events.try_recv().unwrap().name(), "authFailed");
    assert!(events.try_recv().is_err());

    // 断线重连：旧命令通道、回调与克隆句柄全部失效，新代际只接收新命令。
    let (out, mut events) = mpsc::unbounded_channel();
    let (handles, mut published) = mpsc::unbounded_channel();
    let (_shutdown, mut stop) = oneshot::channel();
    let (release, released) = oneshot::channel();
    let (late, callback) = oneshot::channel();
    let notice = |kind: &str| BridgeEvent::from_protocol("1", kind, Value::Null);
    let epoch = generation(
        "1",
        &mut stop,
        &out,
        &handles,
        |_, tx, mut commands| async move {
            tx.send(notice("socketConnecting")).unwrap();
            late.send(tx.clone()).unwrap();
            released.await.unwrap();
            assert_eq!(commands.len(), 1);
            tx.send(notice("socketDisconnected")).unwrap();
            tokio::task::yield_now().await;
            // 模拟旧版自动重连后会消费队列的行为，适配层必须在此之前丢弃整个 Future。
            let _ = commands.recv().await;
            panic!("断线后的旧任务不应继续执行");
        },
    );
    let submit = async {
        let old = published.recv().await.unwrap();
        old.send(IcaCommand::FetchMessages(-7)).unwrap();
        release.send(()).unwrap();
        old
    };
    let (retry, old) = tokio::join!(epoch, submit);
    assert!(matches!(retry, End::Retry));
    assert!(old.send(IcaCommand::FetchMessages(-8)).is_err());
    assert!(callback.await.unwrap().send(notice("onlineData")).is_err());
    assert_eq!(events.try_recv().unwrap().name(), "socketConnecting");
    assert_eq!(events.try_recv().unwrap().name(), "socketDisconnected");
    assert!(events.try_recv().is_err());

    let next = generation(
        "1",
        &mut stop,
        &out,
        &handles,
        |_, tx, mut commands| async move {
            tx.send(notice("socketConnecting")).unwrap();
            assert!(commands.try_recv().is_err());
            assert!(matches!(
                commands.recv().await,
                Some(IcaCommand::FetchMessages(-9))
            ));
            Ok(())
        },
    );
    let submit = async {
        published
            .recv()
            .await
            .unwrap()
            .send(IcaCommand::FetchMessages(-9))
            .unwrap();
    };
    let (retry, ()) = tokio::join!(next, submit);
    assert!(matches!(retry, End::Stop));
}
