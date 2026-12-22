use std::{fs, io::Cursor};

use super::stream::stage;
use super::*;
use crate::app::demo::images::Sample;
use crate::media::nt::image_response;
use crate::model::Message;
use cpui_test::{Harness, Role, Setup};
use image::ImageFormat;
use reqwest::{Client, Url};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn png() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(24, 12)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

async fn response(wire: Vec<u8>) -> reqwest::Response {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 1024];
        assert_ne!(socket.read(&mut request).await.unwrap(), 0);
        socket.write_all(&wire).await.unwrap();
    });
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    image_response(
        &client,
        Url::parse(&format!("http://{address}/image")).unwrap(),
    )
    .await
    .unwrap()
    .unwrap()
}

fn declared(body: &[u8]) -> Vec<u8> {
    let mut wire = format!(
        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    wire.extend_from_slice(body);
    wire
}

#[test]
fn offline_large_image_saves_bundled_original_only_after_directory_selection() {
    let mut h = Harness::with(Setup::new().size(1060, 840), crate::App::default());
    h.click(Role::Button, "离线媒体样片");
    let room = h.app.chat.room();
    let message = room
        .messages
        .iter()
        .find(|m| m.images.first().and_then(Sample::of) == Some(Sample::LargeBlank))
        .unwrap()
        .id;
    let room_id = room.id;
    h.app.chat.history.jump_to_message(room_id, message);
    h.settle();
    let target = tempfile::tempdir().unwrap();
    let (cancelled, _) = h
        .click(Role::Button, "另存原图")
        .file_dialog
        .expect("超限占位应打开文件夹选择器");
    assert!(fs::read_dir(target.path()).unwrap().next().is_none());
    h.ctx.input.file_dialog = Some((cancelled, Vec::new()));
    h.settle();

    let (dialog, _) = h.click(Role::Button, "另存原图").file_dialog.unwrap();
    h.ctx.input.file_dialog = Some((cancelled, vec![target.path().to_owned()]));
    h.settle();
    // 已取消的旧回执不能触发这次重试写盘。
    assert!(fs::read_dir(target.path()).unwrap().next().is_none());
    h.ctx.input.file_dialog = Some((dialog, vec![target.path().to_owned()]));
    h.settle();
    let path = fs::read_dir(target.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let stem = path.file_stem().unwrap().to_str().unwrap();
    let suffix = stem.strip_prefix("image-").unwrap();
    assert!(chrono::NaiveDateTime::parse_from_str(suffix, "%Y%m%d-%H%M%S").is_ok());
    assert_eq!(fs::read(path).unwrap(), Sample::LargeBlank.original());
}

#[tokio::test]
async fn oversize_or_interrupted_stream_leaves_no_file() {
    let image = png();
    let dir = tempfile::tempdir().unwrap();
    let mut chunked =
        b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    for block in [&image[..32], &image[32..]] {
        chunked.extend(format!("{:x}\r\n", block.len()).bytes());
        chunked.extend_from_slice(block);
        chunked.extend_from_slice(b"\r\n");
    }
    chunked.extend_from_slice(b"0\r\n\r\n");
    for wire in [declared(&image), chunked] {
        let result = stage(response(wire).await, dir.path(), 40).await;
        assert!(matches!(result, Err(Error::Limit)));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    let mut short = declared(&image);
    short.truncate(short.len() - 3);
    let result = stage(response(short).await, dir.path(), 1024).await;
    assert!(matches!(result, Err(Error::Network)));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn publish_preserves_bytes_and_does_not_overwrite_a_previous_file() {
    let image = png();
    let dir = tempfile::tempdir().unwrap();
    let existing = dir.path().join("image.png");
    fs::write(&existing, b"previous").unwrap();
    let staged = stage(
        response(declared(&image)).await,
        dir.path(),
        image.len() as u64,
    )
    .await
    .unwrap()
    .unwrap();
    staged.publish().unwrap();
    assert_eq!(fs::read(existing).unwrap(), b"previous");
    assert_eq!(fs::read(dir.path().join("image (1).png")).unwrap(), image);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[tokio::test]
async fn copying_an_archived_original_does_not_use_the_network_publish_limit() {
    let data = png();
    let dir = tempfile::tempdir().unwrap();
    let cached = dir.path().join("cached.png");
    fs::write(&cached, &data).unwrap();
    let limit = 16;
    let remote = stage(response(declared(&data)).await, dir.path(), 1024)
        .await
        .unwrap()
        .unwrap();
    assert!(!remote.within_download_limit(limit));
    let archived = stream::copy_local(&cached, dir.path(), stream::archive_copy_limit(limit))
        .await
        .unwrap();
    assert!(archived.within_download_limit(limit));
    archived.publish_named("原图").unwrap();
    assert_eq!(fs::read(dir.path().join("原图.png")).unwrap(), data);
}

#[tokio::test]
async fn replacing_the_message_image_while_saving_discards_the_staged_file() {
    let url = "https://gchat.qpic.cn/download?fileid=demo";
    let mut chat = Chat::connecting();
    chat.rooms.push(Room {
        id: 7,
        remote_id: -7,
        messages: vec![Message {
            id: 1,
            images: vec![Picture {
                remote: Remote::parse(url),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    let origin = Origin::new(&mut chat, Window::MAIN, 0, 1, 0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let image = png();
    let staged = stage(response(declared(&image)).await, dir.path(), 1024)
        .await
        .unwrap()
        .unwrap();
    let (tx, result) = oneshot::channel();
    assert!(tx.send(Ok(staged)).is_ok());
    let abort = tokio::spawn(std::future::pending::<()>()).abort_handle();
    chat.original_save.state = Some(State::Saving(origin, Job { result, abort }));
    // 相同地址的新代也不能接收旧任务。
    chat.rooms[0].messages[0].images[0].remote = Remote::parse(url);
    update(&mut chat, &[Window::MAIN]);
    assert!(matches!(
        chat.original_save.notice,
        Some((_, Err(Error::Unavailable)))
    ));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
