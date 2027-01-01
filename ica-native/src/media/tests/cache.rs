use super::Cache;

#[test]
fn disk_cache_keeps_small_source_metadata_separate_from_image_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cache.sqlite3");
    let mut cache = Cache::open(&file, 1024, 8).unwrap();
    let key = [7; 32];
    cache
        .put(
            key,
            &[9; 4],
            i64::MIN,
            &super::Meta {
                account: Some(123),
                room: Some(-456),
                message: Some(789),
                width: Some(320),
                height: Some(240),
                source: Some("gchat.qpic.cn".into()),
            },
        )
        .unwrap();
    let row: (i64, i64, i64, i64, i64, String) = cache
        .db
        .query_row(
            "SELECT account, room, message, width, height, source FROM image_info WHERE key = ?1",
            [key.as_slice()],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(row, (123, -456, 789, 320, 240, "gchat.qpic.cn".into()));
}

#[test]
fn disk_cache_migrates_a_legacy_database_without_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cache.sqlite3");
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch(
        "CREATE TABLE image (
            key BLOB PRIMARY KEY, bytes BLOB NOT NULL, touched INTEGER NOT NULL
        ) WITHOUT ROWID;
        INSERT INTO image VALUES (x'0101010101010101010101010101010101010101010101010101010101010101', x'01020304', 1);",
    )
    .unwrap();
    drop(db);

    let mut cache = Cache::open(&file, 8, 8).unwrap();
    cache
        .put([2; 32], &[2; 4], i64::MIN, &super::Meta::default())
        .unwrap();
    assert_eq!(
        cache.get([1; 32], 8, i64::MIN).unwrap(),
        Some(vec![1, 2, 3, 4])
    );
    assert_eq!(
        cache.get([2; 32], 8, i64::MIN).unwrap(),
        Some(vec![2, 2, 2, 2])
    );
}

#[test]
fn disk_cache_keeps_recent_images_across_reopen_and_evicts_to_budget() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cache.sqlite3");
    let mut cache = Cache::open(&file, 8, 8).unwrap();
    cache
        .put([1; 32], &[1; 4], i64::MIN, &super::Meta::default())
        .unwrap();
    cache
        .put([2; 32], &[2; 4], i64::MIN, &super::Meta::default())
        .unwrap();
    cache
        .db
        .execute(
            "UPDATE image SET touched = 0 WHERE key = ?1",
            [&[1u8; 32][..]],
        )
        .unwrap();
    cache
        .put([3; 32], &[3; 4], i64::MIN, &super::Meta::default())
        .unwrap();
    drop(cache);
    let cache = Cache::open(&file, 8, 8).unwrap();
    assert_eq!(cache.get([1; 32], 8, i64::MIN).unwrap(), None);
    assert_eq!(
        cache.get([3; 32], 3, i64::MIN).unwrap(),
        None,
        "不能用磁盘命中绕过单图上限"
    );
    assert_eq!(
        cache.get([3; 32], 4, i64::MIN).unwrap().as_deref(),
        Some(&[3; 4][..])
    );
}

#[test]
fn idle_entries_expire_but_a_hit_keeps_a_promoted_image_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cache.sqlite3");
    let mut cache = Cache::open(&file, 1024, 8).unwrap();
    let (idle, old, stable) = ([1; 32], [2; 32], [3; 32]);
    cache
        .put(idle, b"idle", i64::MIN, &super::Meta::default())
        .unwrap();
    cache
        .put(old, b"seen again", i64::MIN, &super::Meta::default())
        .unwrap();
    cache
        .db
        .execute("UPDATE image SET touched = 100", [])
        .unwrap();
    assert_eq!(
        cache.get(old, 16, 90).unwrap().as_deref(),
        Some(&b"seen again"[..])
    );
    cache.promote(old, stable).unwrap();
    drop(cache);

    let mut cache = Cache::open(&file, 1024, 8).unwrap();
    assert_eq!(cache.get(idle, 16, 101).unwrap(), None);
    assert_eq!(
        cache.get(stable, 16, 101).unwrap().as_deref(),
        Some(&b"seen again"[..])
    );
    cache
        .put([4; 32], b"new", 101, &super::Meta::default())
        .unwrap();
    assert_eq!(
        cache.get(idle, 16, i64::MIN).unwrap(),
        None,
        "已到期的数据会被清除"
    );
    assert_eq!(
        cache.get(old, 16, i64::MIN).unwrap(),
        None,
        "升级旧键不重复存储图片"
    );
}

#[test]
fn offline_samples_reopen_only_their_own_disk_cache() {
    let dir = tempfile::tempdir().unwrap();
    let sample = include_bytes!("../../app/demo/city.png");
    let get = |room| super::get_demo(dir.path(), room, sample);
    assert_eq!(get(17), None);
    assert_eq!(get(17).as_deref(), Some(sample.as_slice()));
    assert_eq!(get(18), None);
    assert!(!dir.path().join("chat-images.sqlite3").exists());
}

#[test]
fn manual_merge_preserves_keys_and_releases_only_the_last_reference() {
    use crate::media::cache_overview::{
        Query,
        duplicates::{merge, scan},
        read_page,
    };
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("cache");
    std::fs::create_dir(&dir).unwrap();
    let mut cache = Cache::open(&dir.join(super::DB_FILE), 8, 6).unwrap();
    let meta = super::Meta::default();
    for key in [[1; 32], [2; 32]] {
        cache.put(key, b"same", i64::MIN, &meta).unwrap();
    }
    let scan = || scan(root.path()).unwrap();
    let plan = scan();
    assert_eq!((plan.summary.copies, plan.summary.bytes), (1, 4));
    // 扫描后第二个键被同长度的新内容覆盖，整组都不能提交。
    cache.put([2; 32], b"diff", i64::MIN, &meta).unwrap();
    assert_eq!(merge(root.path(), plan).unwrap().copies, 0);
    assert_eq!(cache.get([2; 32], 4, i64::MIN).unwrap().unwrap(), b"diff");
    cache.put([2; 32], b"same", i64::MIN, &meta).unwrap();
    merge(root.path(), scan()).unwrap();
    cache.promote([1; 32], [3; 32]).unwrap();
    cache.put([4; 32], b"same", i64::MIN, &meta).unwrap();
    let page = read_page(Some(root.path()), false, &Query::page(10)).unwrap();
    assert_eq!((page.count, page.bytes), (3, 8), "新副本必须等手动合并");
    assert_eq!(merge(root.path(), scan()).unwrap().bytes, 4);
    cache.remove([2; 32]).unwrap();
    cache.put([4; 32], b"else", i64::MIN, &meta).unwrap();
    assert!(cache.get([3; 32], 3, i64::MIN).unwrap().is_none());
    assert_eq!(cache.get([3; 32], 4, i64::MIN).unwrap().unwrap(), b"same");
    cache.remove([3; 32]).unwrap();
    let page = read_page(Some(root.path()), false, &Query::page(10)).unwrap();
    assert_eq!((page.count, page.bytes), (1, 4));
    assert_eq!(
        cache
            .db
            .query_row("SELECT count(*) FROM image_shared", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
