use super::*;
use crate::model::{Message, Picture};
use tokio::sync::mpsc;

mod cache_overview;

fn room(account: usize) -> Room {
    let remote = Remote::parse("https://gchat.qpic.cn/download?fileid=demo").unwrap();
    Room {
        account,
        id: 8,
        remote_id: -8,
        messages: vec![Message {
            id: 1,
            images: vec![
                Picture {
                    remote: Some(remote),
                    ..Default::default()
                };
                4
            ],
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn chat_loader_applies_shared_concurrency_limit_without_affecting_default_loaders() {
    let mut chat = Loader::chat();
    assert_eq!(chat.slots.available_permits(), 5);
    chat.set_chat_concurrency(1);
    assert_eq!(chat.slots.available_permits(), 1);
    chat.set_chat_concurrency(20);
    assert_eq!(chat.slots.available_permits(), 20);

    // 降低上限不会打断在途任务，但它们随后归还的旧许可不能让新上限回涨。
    let old_slots = chat.slots.clone();
    let in_flight: Vec<_> = (0..10)
        .map(|_| old_slots.clone().try_acquire_owned().unwrap())
        .collect();
    chat.set_chat_concurrency(5);
    assert_eq!(chat.slots.available_permits(), 5);
    assert_eq!(old_slots.available_permits(), 10);
    drop(in_flight);
    assert_eq!(chat.slots.available_permits(), 5);
    chat.set_chat_concurrency(12);
    assert_eq!(chat.slots.available_permits(), 12);

    let ordinary = Loader::default();
    assert_eq!(ordinary.slots.available_permits(), MAX_PENDING);
}

fn click(
    loader: &mut Loader,
    runtime: &Runtime,
    room: &mut Room,
    index: usize,
) -> Result<(), &'static str> {
    let (tx, _) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new(room.account.to_string(), tx);
    loader.request(
        runtime,
        handle,
        None,
        Arc::new(|| {}),
        room,
        Request {
            message: 1,
            index,
            quality: Quality::Original,
        },
    )
}

// 单线程运行时不推进网络任务，直接投递已完成的模拟结果。
fn deliver(job: &mut Pending, outcome: Loaded) {
    let (tx, rx) = oneshot::channel();
    job.result = rx;
    assert!(tx.send(outcome).is_ok());
}

#[test]
fn failed_picture_retries_only_its_own_slot_and_cancel_drops_queued_results() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let mut loader = Loader::default();
    let mut rooms = [room(1), room(2)];
    let (wake, mut wakes) = mpsc::unbounded_channel();
    let (tx, _) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    loader
        .request(
            &rt,
            handle,
            None,
            Arc::new(move || wake.send(()).unwrap()),
            &mut rooms[0],
            Request {
                message: 1,
                index: 1,
                quality: Quality::Original,
            },
        )
        .unwrap();
    click(&mut loader, &rt, &mut rooms[0], 1).unwrap();
    assert_eq!(loader.pending.len(), 1);
    // 测试构建拒绝真实传输，失败仍须唤醒 UI 并允许下一次点击。
    rt.block_on(wakes.recv()).unwrap();
    assert!(loader.poll(&mut rooms));
    let pic = &rooms[0].messages[0].images[1];
    assert!(!pic.loading && pic.error.is_some());
    click(&mut loader, &rt, &mut rooms[0], 1).unwrap();
    click(&mut loader, &rt, &mut rooms[1], 1).unwrap();
    let tasks: Vec<_> = loader.pending.iter().map(|job| job.abort.clone()).collect();
    let original = Arc::<[u8]>::from([7]);
    let bytes = Arc::downgrade(&original);
    for job in &mut loader.pending {
        deliver(
            job,
            Ok(LoadedImage::Inline(original.clone(), Quality::Original)),
        );
    }
    drop(original);
    loader.cancel(2, &mut rooms);
    rooms.swap(0, 1);
    assert!(loader.poll(&mut rooms));
    let pics = &rooms[1].messages[0].images;
    assert!(pics[1].error.is_none() && pics[1].bytes.as_deref() == Some(&[7]));
    assert!(pics[0].bytes.is_none());
    let cancelled = &rooms[0].messages[0].images[1];
    assert!(cancelled.bytes.is_none() && !cancelled.loading);
    rooms[1].messages.clear();
    // 在同一运行时内让 abort 完成；不能关停运行时后再断言请求已释放。
    rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(2), async {
            while tasks.iter().any(|job| !job.is_finished()) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("媒体任务取消后未能及时结束");
    });
    assert!(loader.pending.is_empty());
    assert_eq!(loader.slots.available_permits(), MAX_PENDING);
    assert!(bytes.upgrade().is_none(), "撤回后不可保留已下载字节");
    assert!(
        loader.cached.front().unwrap().0.stamp.expired(),
        "撤回后不可保留签名"
    );
    // 继续使用同一运行时与加载器，新消息能立即获得全部并发名额。
    rooms[1] = room(1);
    for index in 0..MAX_PENDING {
        click(&mut loader, &rt, &mut rooms[1], index).unwrap();
    }
    loader.cancel(1, &mut rooms);
}

#[test]
fn timeout_releases_permits_and_source_without_restarting_the_runtime() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_time()
        .build()
        .unwrap();
    let mut loader = Loader {
        stalled_timeout: Some(Duration::from_millis(5)),
        ..Loader::default()
    };
    let mut rooms = [room(1)];
    let (wake, mut wakes) = mpsc::unbounded_channel();
    let (tx, _rx) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(move || wake.send(()).unwrap());
    // 同一槽反复超时超过并发上限，若任何一次泄漏许可，后续请求就无法启动。
    for _ in 0..=MAX_PENDING {
        loader
            .request(
                &rt,
                handle.clone(),
                None,
                notify.clone(),
                &mut rooms[0],
                Request {
                    message: 1,
                    index: 0,
                    quality: Quality::Original,
                },
            )
            .unwrap();
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(2), wakes.recv())
                .await
                .unwrap()
                .unwrap();
        });
        assert!(loader.poll(&mut rooms));
        let pic = &rooms[0].messages[0].images[0];
        assert!(!pic.loading && pic.error.is_some() && pic.bytes.is_none());
        assert!(loader.pending.is_empty() && loader.cached.is_empty());
        assert_eq!(loader.slots.available_permits(), MAX_PENDING);
    }
    let stamp = rooms[0].messages[0].images[0]
        .remote
        .as_ref()
        .unwrap()
        .stamp();
    rooms[0].messages.clear();
    rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(2), async {
            while !stamp.expired() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("超时的传输仍持有被撤回的图片来源");
    });
}

#[test]
fn preview_upgrades_keep_the_failure_fallback_and_detect_gif_before_fetching_original() {
    // 普通预览先到位，重试原图失败时保留预览；再次成功才用原图替换预览和缓存项。
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut loader = Loader::default();
    let mut rooms = [room(1)];
    rooms[0].messages[0].images[0].original_size = Some(3_000);
    let (tx, _) = mpsc::unbounded_channel();
    loader
        .request(
            &rt,
            BridgeHandle::new("1".into(), tx),
            None,
            Arc::new(|| {}),
            &mut rooms[0],
            Request {
                message: 1,
                index: 0,
                quality: Quality::Preview,
            },
        )
        .unwrap();
    deliver(
        &mut loader.pending[0],
        Ok(LoadedImage::Inline(Arc::from([7]), Quality::Preview)),
    );
    assert!(loader.poll(&mut rooms));
    click(&mut loader, &rt, &mut rooms[0], 0).unwrap();
    deliver(&mut loader.pending[0], Err("网络中断".into()));
    assert!(loader.poll(&mut rooms));
    let pic = &rooms[0].messages[0].images[0];
    assert!(pic.error.is_some() && pic.bytes.is_none());
    assert_eq!(pic.preview.as_deref(), Some([7].as_slice()));
    assert_eq!(pic.original_size, Some(3_000), "缩略图不能覆盖附件声明");
    click(&mut loader, &rt, &mut rooms[0], 0).unwrap();
    deliver(
        &mut loader.pending[0],
        Ok(LoadedImage::Inline(Arc::from([8, 9]), Quality::Original)),
    );
    assert!(loader.poll(&mut rooms));
    let pic = &rooms[0].messages[0].images[0];
    assert!(pic.error.is_none() && pic.preview.is_none());
    assert_eq!(pic.bytes.as_deref(), Some([8, 9].as_slice()));
    assert_eq!(pic.original_size, Some(2), "完整原图应覆盖旧声明");
    assert_eq!(loader.cached.len(), 1);
    assert_eq!(loader.cached[0].1, 2);

    // QQ 720 规格会返回单帧 GIF 预览；Bridge 给的 type 仍是 image/jpeg。
    let mut loader = Loader::default();
    let mut rooms = [room(1)];
    let (tx, _) = mpsc::unbounded_channel();
    let handle = BridgeHandle::new("1".into(), tx);
    loader
        .request(
            &rt,
            handle.clone(),
            None,
            Arc::new(|| {}),
            &mut rooms[0],
            Request {
                message: 1,
                index: 0,
                quality: Quality::Preview,
            },
        )
        .unwrap();
    deliver(
        &mut loader.pending[0],
        Ok(LoadedImage::Inline(
            Arc::from(&b"GIF89a"[..]),
            Quality::Preview,
        )),
    );
    assert!(loader.poll(&mut rooms));
    let pic = &rooms[0].messages[0].images[0];
    assert!(pic.gif && pic.preview.is_some() && pic.bytes.is_none());
    assert_eq!(pic.original_size, None, "只有缩略图时原图大小应保持未知");
    // 自动补图仍按偏好传入 Preview，但已识别的 GIF 必须跳过“已有预览”并拉原图。
    loader
        .request(
            &rt,
            handle,
            None,
            Arc::new(|| {}),
            &mut rooms[0],
            Request {
                message: 1,
                index: 0,
                quality: Quality::Preview,
            },
        )
        .unwrap();
    let pic = &rooms[0].messages[0].images[0];
    assert!(pic.loading);
    deliver(
        &mut loader.pending[0],
        Ok(LoadedImage::Inline(
            Arc::from(&b"GIF89a-original"[..]),
            Quality::Original,
        )),
    );
    assert!(loader.poll(&mut rooms));
    let pic = &rooms[0].messages[0].images[0];
    assert!(pic.gif && pic.bytes.is_some() && pic.preview.is_none());
}

#[test]
fn cache_eviction_keeps_the_cap_until_click_or_room_reentry() {
    // 上限是硬约束，超出就淘汰。被淘汰的图片留一条标记，自动加载不会立刻把它下回来，
    // 否则可见图片多到装不下时会形成"淘汰 → 再请求"的循环。
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut loader = Loader {
        max_images: 32,
        ..Default::default()
    };
    let mut rooms = [room(1)];
    let remote = rooms[0].messages[0].images[0].remote.clone().unwrap();
    rooms[0].messages[0].images = (0..41)
        .map(|_| Picture {
            remote: Some(remote.clone()),
            ..Default::default()
        })
        .collect();
    for index in 0..40 {
        click(&mut loader, &rt, &mut rooms[0], index).unwrap();
        deliver(
            &mut loader.pending[0],
            Ok(LoadedImage::Inline(
                Arc::from([index as u8]),
                Quality::Original,
            )),
        );
        loader.poll(&mut rooms);
        // 取消的任务要等运行时回收后才归还并发名额。
        rt.block_on(tokio::task::yield_now());
    }
    assert_eq!(loader.cached.len(), loader.max_images);
    {
        let pics = &rooms[0].messages[0].images;
        assert!(pics[0].bytes.is_none());
        assert_eq!(pics[0].error, Some(EVICTED));
        assert!(pics[40].error.is_none());
    }
    // 点按重试会清掉标记并重新请求。
    click(&mut loader, &rt, &mut rooms[0], 0).unwrap();
    let pic = &rooms[0].messages[0].images[0];
    assert!(pic.loading && pic.error.is_none());
    reopen(&mut rooms[0]);
    assert!(crate::chat::history::auto_ready(
        &rooms[0].messages[0].images[1]
    ));
    loader.cancel(1, &mut rooms);
}

#[test]
fn bounded_pending_jobs_cannot_overwrite_a_new_message_generation() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut loader = Loader::default();
    let mut rooms = [room(1)];
    for i in 0..MAX_PENDING {
        click(&mut loader, &rt, &mut rooms[0], i).unwrap();
    }
    assert!(click(&mut loader, &rt, &mut rooms[0], MAX_PENDING).is_err());
    assert!(!rooms[0].messages[0].images[MAX_PENDING].loading);
    deliver(
        &mut loader.pending[0],
        Ok(LoadedImage::Inline(Arc::from([1]), Quality::Original)),
    );
    rooms[0] = room(1);
    rooms[0].messages[0].images[0].loading = true;
    assert!(!loader.poll(&mut rooms));
    assert!(loader.pending.is_empty());
    assert!(rooms[0].messages[0].images[0].bytes.is_none());
}

#[test]
fn an_old_message_generation_or_changed_account_cannot_publish_a_large_original() {
    let mut rooms = [room(1)];
    let remote = rooms[0].messages[0].images[0].remote.clone().unwrap();
    let target = Target {
        account: 1,
        room: 8,
        remote_room: -8,
        message: 1,
        index: 0,
        stamp: remote.stamp(),
    };
    let reading = ica_config::cpui::Reading {
        archive_large_chat_images: true,
        ..Default::default()
    };
    let temp = tempfile::tempdir().unwrap();
    let mut loader = Loader::chat();
    let key = remote.archive_key(22, -8);
    let stage = || {
        let guard = archive::Guard::open(temp.path().to_owned()).unwrap();
        ArchiveReady {
            key: key.clone(),
            uid: 22,
            manual: false,
            staged: original_save::stream::Staged::fixture(temp.path(), b"demo"),
            guard,
        }
    };
    let set_fallback = |rooms: &mut [Room]| {
        rooms[0].messages[0].images[0].image_limit = Some(ChatImageLimit::OriginalNotPreviewable);
    };
    let before = |rooms: &[Room]| rooms[0].messages[0].images[0].image_limit;
    set_fallback(&mut rooms);
    loader.archives.push((target.clone(), stage()));
    assert!(!loader.publish_archives(&mut rooms, reading, |_| Some(23)));
    assert!(archive::find(temp.path(), &key, 32).is_none());
    assert_eq!(before(&rooms), Some(ChatImageLimit::OriginalNotPreviewable));

    loader.archives.push((target.clone(), stage()));
    let off = ica_config::cpui::Reading {
        archive_large_chat_images: false,
        ..reading
    };
    let pic = &mut rooms[0].messages[0].images[0];
    pic.image_limit = Some(ChatImageLimit::LocalPreview);
    pic.preview = Some(Arc::from([1, 2, 3]));
    assert!(loader.publish_archives(&mut rooms, off, |_| Some(22)));
    assert_eq!(before(&rooms), None);
    assert_eq!(
        rooms[0].messages[0].images[0].preview.as_deref(),
        Some([1, 2, 3].as_slice())
    );
    assert!(archive::find(temp.path(), &key, 32).is_none());
    set_fallback(&mut rooms);

    // 单次显式加载不打开自动归档，也不受普通下载限额限制；已下载原图正常发布。
    let mut explicit = stage();
    explicit.manual = true;
    explicit.staged.bytes = 48 << 20;
    loader.archives.push((target.clone(), explicit));
    assert!(loader.publish_archives(&mut rooms, off, |_| Some(22)));
    assert_eq!(
        std::fs::read(archive::find(temp.path(), &key, 32).unwrap()).unwrap(),
        b"demo"
    );
    std::fs::remove_file(archive::find(temp.path(), &key, 32).unwrap()).unwrap();
    set_fallback(&mut rooms);

    let mut too_large = stage();
    too_large.staged.bytes = 33 << 20;
    loader.archives.push((target.clone(), too_large));
    assert!(loader.publish_archives(&mut rooms, reading, |_| Some(22)));
    assert_eq!(before(&rooms), Some(ChatImageLimit::Configured(32 << 20)));
    set_fallback(&mut rooms);

    loader.archives.push((target.clone(), stage()));
    assert!(loader.publish_archives(&mut rooms, reading, |_| Some(22)));
    assert_eq!(before(&rooms), Some(ChatImageLimit::ArchivedOriginal));
    std::fs::remove_file(archive::find(temp.path(), &key, 32).unwrap()).unwrap();

    loader.archives.push((target, stage()));
    rooms[0].messages[0].images[0].remote =
        Remote::parse("https://gchat.qpic.cn/download?fileid=demo");
    set_fallback(&mut rooms);
    assert!(!loader.publish_archives(&mut rooms, reading, |_| Some(22)));
    assert!(archive::find(temp.path(), &key, 32).is_none());
    assert_eq!(before(&rooms), Some(ChatImageLimit::OriginalNotPreviewable));
    assert_eq!(
        std::fs::read_dir(temp.path()).unwrap().count(),
        1,
        "只剩跨进程锁文件"
    );
}
