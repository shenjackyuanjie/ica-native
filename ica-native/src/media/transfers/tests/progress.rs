use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cpui::{Shortcut, Window};
use cpui_test::{Harness, Role, Setup};
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
    time::{sleep, timeout},
};

use super::{button_near, key_of, two_accounts};
use crate::ica::{BridgeEvent, types::files::MessageFile};
use crate::media::transfers::{JobStatus, on_event, storage};
use crate::model::Message;

#[test]
fn chat_attachment_download_progress_stays_in_the_originating_window() {
    let (mut app, _commands) = two_accounts();
    let index = key_of(&app, 1, -7).index(&app.chat).unwrap();
    app.chat.select(index);
    let name = "下载进度样本.pdf";
    app.chat.rooms[index].messages = vec![Message {
        id: 90,
        remote_id: "download-progress-sample".into(),
        downloads: vec![MessageFile {
            file_type: "application/pdf".into(),
            name: Some(name.into()),
            fid: Some("synthetic-file-id".into()),
            ..Default::default()
        }],
        ..Default::default()
    }];
    let setup = Setup::new().size(1100, 800);
    let mut main = Harness::with(setup.clone(), app);
    let child = main.click(Role::Button, "独立窗口打开").open_windows[0].0;
    let windows = [Window::MAIN, child];
    main.ctx.set_windows(Window::MAIN, &windows);
    let mut detached = Harness::with(setup, std::mem::take(&mut main.app));
    detached.ctx.set_windows(child, &windows);
    detached.settle();

    let button = button_near(&detached, name, "下载");
    detached.click_at(button);
    detached.settle();
    let title = "文件传输与自动下载";
    detached.get(Role::Dialog, title);
    detached.get(Role::Label, "正在获取地址…");

    // 模拟同一 App 先绘制主窗再绘制独立窗，两窗各自持有原生 CPUI 上下文。
    std::mem::swap(&mut main.app, &mut detached.app);
    main.settle();
    assert!(main.find(Role::Dialog, title).is_none());
    std::mem::swap(&mut main.app, &mut detached.app);

    on_event(
        &mut detached.app.chat,
        10001,
        &BridgeEvent::from_protocol(
            "1",
            "fileManagerResponse",
            json!({"gin": 7, "event": "download", "ack": "https://ftn.qq.com/sample"}),
        ),
    );
    let job = &detached.app.chat.transfers.jobs[0];
    assert_eq!(job.status, JobStatus::Downloading);
    job.progress.store(1024, Ordering::Relaxed);
    detached.frame();
    detached.get(Role::Label, "下载中 · 已下载 1024 字节 · 总大小未知");
    assert!(detached.all(Role::ProgressIndicator).is_empty());

    let job = &mut detached.app.chat.transfers.jobs[0];
    job.response_size.store(4096, Ordering::Relaxed);
    let (complete, result) = std::sync::mpsc::channel();
    job.rx = Some(result);
    detached.advance(Duration::from_millis(130));
    let bar = detached.only(Role::ProgressIndicator);
    assert_eq!(bar.node.numeric_value(), Some(0.25));

    detached.app.chat.transfers.jobs[0]
        .progress
        .store(2048, Ordering::Relaxed);
    detached.advance(Duration::from_millis(130));
    assert_eq!(
        detached.only(Role::ProgressIndicator).node.numeric_value(),
        Some(0.5)
    );
    detached.click(Role::Button, "关闭");
    detached.settle();
    assert!(detached.find(Role::Dialog, title).is_none());
    complete.send(Ok(name.into())).unwrap();
    cpui::doctest::update(|app| detached.app.chat.transfers.update(app));
    detached.shortcut(Shortcut::command('d').shift());
    detached.settle();
    detached.get(Role::Label, &format!("已完成：{name}"));
}

#[tokio::test]
async fn chat_attachment_download_progress_uses_response_body_bytes_before_completion() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (release, proceed) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabc")
            .await
            .unwrap();
        proceed.await.unwrap();
        socket.write_all(b"def").await.unwrap();
    });
    let loaded = AtomicU64::new(0);
    let total = AtomicU64::new(0);
    let read = async {
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(url)
            .send()
            .await
            .unwrap();
        storage::read_response(response, "localhost", None, &loaded, &total).await
    };
    let observe = async {
        while loaded.load(Ordering::Acquire) == 0 {
            sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(loaded.load(Ordering::Acquire), 3);
        assert_eq!(total.load(Ordering::Relaxed), 6);
        release.send(()).unwrap();
    };
    let (bytes, ()) = timeout(Duration::from_secs(5), async {
        tokio::join!(read, observe)
    })
    .await
    .expect("首批响应体未在连接完成前报告进度");
    assert_eq!(bytes.unwrap(), b"abcdef");
    assert_eq!(loaded.load(Ordering::Acquire), 6);
    server.await.unwrap();
}
