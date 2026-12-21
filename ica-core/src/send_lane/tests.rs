use super::*;
use crate::NoticerSendPayload;
use crate::types::message::SendMessage;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::{Notify, mpsc, oneshot};

fn noticer(content: &str) -> (IcaCommand, oneshot::Receiver<Result<(), String>>) {
    let (result_tx, result_rx) = oneshot::channel();
    (
        IcaCommand::SendNoticerMessage {
            payload: NoticerSendPayload {
                room_id: -7,
                content: content.to_string(),
                images: Vec::new(),
                as_sticker: false,
            },
            result_tx,
        },
        result_rx,
    )
}

fn payload_of(command: IcaCommand) -> (String, oneshot::Sender<Result<(), String>>) {
    match command {
        IcaCommand::SendNoticerMessage { payload, result_tx } => (payload.content, result_tx),
        _ => panic!("测试只提交 Noticer 发送命令"),
    }
}

#[tokio::test]
async fn blocked_send_does_not_stall_event_loop_and_keeps_submission_order() {
    let (tx, rx) = mpsc::channel(8);
    let release = Arc::new(Notify::new());
    let log = Arc::new(Mutex::new(Vec::<String>::new()));
    let (started_tx, started_rx) = oneshot::channel();
    let started_tx = Arc::new(Mutex::new(Some(started_tx)));
    let worker_log = Arc::clone(&log);
    let worker_release = Arc::clone(&release);
    let worker = tokio::spawn(run_commands(rx, move |command| {
        let log = Arc::clone(&worker_log);
        let release = Arc::clone(&worker_release);
        let started_tx = Arc::clone(&started_tx);
        async move {
            let (content, result_tx) = payload_of(command);
            log.lock().unwrap().push(format!("start:{content}"));
            let first = started_tx.lock().unwrap().take();
            if let Some(started_tx) = first {
                let _ = started_tx.send(());
                release.notified().await;
            }
            log.lock().unwrap().push(format!("end:{content}"));
            let _ = result_tx.send(Ok(()));
        }
    }));

    let (first, first_rx) = noticer("first");
    assert!(try_submit(&tx, first, &None, "1"));
    tokio::time::timeout(Duration::from_secs(1), started_rx)
        .await
        .expect("首条发送应已开始")
        .unwrap();

    // 首条发送卡住期间，事件循环仍能处理信号并继续提交后续命令。
    let (signal_tx, mut signal_rx) = mpsc::unbounded_channel();
    signal_tx.send("connection-event").unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), signal_rx.recv())
            .await
            .is_ok_and(|value| value == Some("connection-event"))
    );
    let (second, mut second_rx) = noticer("second");
    let (third, third_rx) = noticer("third");
    assert!(try_submit(&tx, second, &None, "1"));
    assert!(try_submit(&tx, third, &None, "1"));
    assert!(
        matches!(
            second_rx.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ),
        "同一账号后续发送必须等待前一条完成"
    );

    release.notify_one();
    for result in [first_rx, second_rx, third_rx] {
        let value = tokio::time::timeout(Duration::from_secs(1), result)
            .await
            .expect("发送回执不应超时")
            .expect("回执通道应保持打开");
        assert_eq!(value, Ok(()));
    }
    drop(tx);
    worker.await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "start:first",
            "end:first",
            "start:second",
            "end:second",
            "start:third",
            "end:third"
        ]
    );
}

#[tokio::test]
async fn disconnect_abort_closes_inflight_and_queued_receipts_without_timeout() {
    let (tx, rx) = mpsc::channel(8);
    let (started_tx, started_rx) = oneshot::channel();
    let started_tx = Arc::new(Mutex::new(Some(started_tx)));
    let worker = tokio::spawn(run_commands(rx, move |command| {
        let started_tx = Arc::clone(&started_tx);
        async move {
            let (_, result_tx) = payload_of(command);
            if let Some(started_tx) = started_tx.lock().unwrap().take() {
                let _ = started_tx.send(());
            }
            let _hold_inflight_receipt = result_tx;
            std::future::pending::<()>().await;
        }
    }));
    let (first, first_rx) = noticer("inflight");
    assert!(try_submit(&tx, first, &None, "1"));
    tokio::time::timeout(Duration::from_secs(1), started_rx)
        .await
        .expect("首条发送应已开始")
        .unwrap();
    let (second, second_rx) = noticer("queued");
    assert!(try_submit(&tx, second, &None, "1"));

    // 连接代际结束时上层中止发送任务；在途与排队命令都立即失败。
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    assert!(
        matches!(
            tokio::time::timeout(Duration::from_millis(200), first_rx).await,
            Ok(Err(_))
        ),
        "在途回执应随任务中止立即关闭"
    );
    assert!(
        matches!(
            tokio::time::timeout(Duration::from_millis(200), second_rx).await,
            Ok(Err(_))
        ),
        "排队回执应随队列丢弃立即关闭"
    );
}

#[tokio::test]
async fn full_queue_rejects_new_commands_with_existing_receipt_shapes() {
    let (tx, rx) = mpsc::channel(1);
    let release = Arc::new(Notify::new());
    let (started_tx, started_rx) = oneshot::channel();
    let started_tx = Arc::new(Mutex::new(Some(started_tx)));
    let worker_release = Arc::clone(&release);
    let worker = tokio::spawn(run_commands(rx, move |command| {
        let release = Arc::clone(&worker_release);
        let started_tx = Arc::clone(&started_tx);
        async move {
            let (_, result_tx) = payload_of(command);
            if let Some(started_tx) = started_tx.lock().unwrap().take() {
                let _ = started_tx.send(());
            }
            release.notified().await;
            let _ = result_tx.send(Ok(()));
        }
    }));
    let (event_tx, mut event_rx) = mpsc::unbounded_channel();
    let (first, first_rx) = noticer("running");
    assert!(try_submit(&tx, first, &Some(event_tx.clone()), "1"));
    tokio::time::timeout(Duration::from_secs(1), started_rx)
        .await
        .unwrap()
        .unwrap();
    let (queued, _queued_rx) = noticer("queued");
    assert!(try_submit(&tx, queued, &Some(event_tx.clone()), "1"));
    let (rejected, rejected_rx) = noticer("overflow");
    assert!(!try_submit(&tx, rejected, &Some(event_tx.clone()), "1"));
    let explicit = tokio::time::timeout(Duration::from_millis(100), rejected_rx)
        .await
        .expect("Noticer 命令应立即收到失败回执")
        .unwrap();
    assert!(explicit.is_err());
    let message = IcaCommand::SendMessage(SendMessage::new("聊天".into(), -7, None));
    assert!(!try_submit(&tx, message, &Some(event_tx.clone()), "1"));
    let event = event_rx.try_recv().expect("GUI 发送应收到 commandFailed");
    assert_eq!(event.name(), "commandFailed");
    assert_eq!(event.payload()["kind"], "sendMessage");
    assert_eq!(event.payload()["roomId"], -7);
    // 直发 raw 不带回执；持有待核回执号的 raw 必须在同一个失败事件里原样回传。
    assert!(!try_submit(
        &tx,
        IcaCommand::SendRawMessage {
            room_id: -8,
            content: serde_json::json!([]),
        },
        &Some(event_tx.clone()),
        "1",
    ));
    let plain = event_rx.try_recv().expect("直发 raw 拒绝应反馈");
    assert_eq!(plain.payload()["kind"], "sendRawMessage");
    assert_eq!(plain.payload()["roomId"], -8);
    assert!(plain.payload().get("receipt").is_none());
    let tracked = IcaCommand::SendRawMessageTracked {
        room_id: -9,
        content: serde_json::json!([]),
        receipt: 42,
    };
    assert!(is_send_command(&tracked));
    assert!(!try_submit(&tx, tracked, &Some(event_tx.clone()), "1"));
    let tracked = event_rx.try_recv().expect("待核 raw 拒绝应反馈");
    assert_eq!(tracked.payload()["kind"], "sendRawMessage");
    assert_eq!(tracked.payload()["roomId"], -9);
    assert_eq!(tracked.payload()["receipt"], 42);
    assert_eq!(
        event_rx.try_recv().unwrap_err(),
        mpsc::error::TryRecvError::Empty
    );

    release.notify_waiters();
    let _ = tokio::time::timeout(Duration::from_secs(1), first_rx).await;
    worker.abort();
}
