use super::*;

#[test]
fn old_cache_entries_are_reclaimed_when_reopened_and_lock_is_exclusive() {
    let tmp = tempfile::tempdir().unwrap();
    let directory = tmp.path().to_owned();
    let old = directory.join(format!("{}.jpg", key(1, 7, "demo")));
    fs::write(&old, [7; 8]).unwrap();
    let orphan = directory.join(".ica-original-aborted");
    fs::write(&orphan, [0; 5]).unwrap();
    let guard = Guard::open(directory.clone()).unwrap();
    assert!(!orphan.exists());
    assert!(matches!(Guard::open(directory.clone()), Err(Failure::Busy)));
    assert_eq!(find(&directory, &key(1, 7, "demo"), 8), Some(old));
    assert!(find(&directory, &key(2, 7, "demo"), 8).is_none());
    assert!(find(&directory, &key(1, 8, "demo"), 8).is_none());
    drop(guard);
    assert!(Guard::open(directory).is_ok());
}

#[test]
fn a_second_local_archive_waits_for_the_first_to_release_its_lock() {
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let first = Guard::acquire(dir.path().to_owned()).await.unwrap();
        let next = Guard::acquire(dir.path().to_owned());
        tokio::pin!(next);
        tokio::select! {
            biased;
            _ = &mut next => panic!("同进程任务不得绕开仍在使用的归档仓库"),
            () = tokio::task::yield_now() => {}
        }
        drop(first);
        assert!(next.await.is_ok());
    });
}

#[test]
fn loaded_directory_enforces_both_caps_when_publishing_and_uses_the_full_scope() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let keys = [key(1, 7, "demo"), key(2, 7, "demo"), key(1, 8, "demo")];
    fs::write(folder.join(format!("{}.jpg", keys[0])), [1; 3]).unwrap();
    fs::write(folder.join(format!("{}.jpg", keys[1])), [2; 3]).unwrap();
    let guard = Guard::open(folder.to_owned()).unwrap();
    make_room(folder, 4, 6, 3).unwrap();
    publish(Staged::fixture(folder, &[3; 4]), &keys[2], &guard).unwrap();
    assert!(find(folder, &keys[0], 10).is_none());
    assert!(find(folder, &keys[1], 10).is_none());
    assert!(find(folder, &keys[2], 3).is_none());
    make_room(folder, 1, 6, 1).unwrap();
    publish(Staged::fixture(folder, &[4]), &keys[0], &guard).unwrap();
    assert!(find(folder, &keys[2], 10).is_none());
    assert_eq!(fs::read(find(folder, &keys[0], 10).unwrap()).unwrap(), [4]);
}

#[test]
fn preview_keeps_aspect_ratio_but_refuses_oversize_disk_input_before_decoding() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preview.png");
    image::DynamicImage::new_rgb8(1200, 300)
        .save(&path)
        .unwrap();
    let preview = preview(&path, super::super::CHAT_IMAGE_BUFFER_BYTES as u64).unwrap();
    let scaled = crate::media::viewer::decode(&preview).unwrap();
    assert_eq!((scaled.width(), scaled.height()), (720, 180));
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len((32 << 20) + 1)
        .unwrap();
    assert!(super::preview(&path, 1 << 30).is_none());
}
