use std::{
    fs,
    time::{Duration, SystemTime},
};

use rusqlite::{Connection, params};

use crate::media::{archive, cache, cache_overview};

#[test]
fn cache_overview_counts_all_disk_entries_without_renewing_or_reading_originals() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("cache");
    let archive = dir.join(archive::DIRECTORY);
    fs::create_dir_all(&archive).unwrap();
    let db_path = dir.join(cache::DB_FILE);
    let db = Connection::open(&db_path).unwrap();
    db.execute_batch("CREATE TABLE image (key BLOB PRIMARY KEY, bytes BLOB NOT NULL, touched INTEGER NOT NULL) WITHOUT ROWID;").unwrap();
    for n in 1..=25u8 {
        db.execute(
            "INSERT INTO image VALUES (?1, ?2, ?3)",
            params![
                [n; 32].as_slice(),
                vec![n; usize::from(n)],
                i64::from(n) * 1_000_000
            ],
        )
        .unwrap();
    }
    let db_before = fs::read(&db_path).unwrap();
    let original = archive.join(format!("{}.jpg", "a".repeat(64)));
    // 任意字节即可：概览应只查看文件元数据，不探测或解码原图正文。
    fs::write(&original, b"not an image").unwrap();
    let times =
        fs::FileTimes::new().set_accessed(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000));
    fs::File::options()
        .write(true)
        .open(&original)
        .unwrap()
        .set_times(times)
        .unwrap();
    let meta = fs::metadata(&original).unwrap();
    let touched = meta.accessed().unwrap();
    let modified = meta.modified().unwrap();
    fs::write(archive.join(".ica-original-unpublished"), b"not yet cached").unwrap();
    fs::write(archive.join("other.jpg"), b"not managed").unwrap();
    fs::write(archive.join(".quota-lock"), []).unwrap();
    fs::create_dir(archive.join(format!("{}.png", "b".repeat(64)))).unwrap();

    let snapshot = cache_overview::read(Some(root.path()));
    let ordinary = snapshot.ordinary.unwrap();
    assert_eq!(
        (ordinary.count, ordinary.bytes, ordinary.recent.len()),
        (25, 325, 20)
    );
    assert_eq!(ordinary.recent[0].bytes, 25);
    assert_eq!(ordinary.recent[0].time.unwrap().timestamp(), 25);
    assert_eq!(ordinary.recent.last().unwrap().bytes, 6);
    assert!(ordinary.recent.iter().all(|entry| entry.format.is_none()));
    assert_eq!(
        fs::read(&db_path).unwrap(),
        db_before,
        "不可刷新 SQLite 的 LRU 时间或改动数据"
    );

    let originals = snapshot.originals.unwrap();
    assert_eq!((originals.count, originals.bytes), (1, 12));
    assert_eq!(originals.recent[0].format.as_deref(), Some("JPEG"));
    assert_eq!(
        originals.recent[0].time.unwrap(),
        chrono::DateTime::<chrono::Utc>::from(modified)
    );
    let after = fs::metadata(original).unwrap();
    assert_eq!(after.accessed().unwrap(), touched);
    assert_eq!(after.modified().unwrap(), modified);
    assert!(archive.join(".ica-original-unpublished").is_file());
}

#[test]
fn cache_overview_does_not_create_sidecars_for_an_externally_changed_wal_database() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("cache");
    fs::create_dir(&dir).unwrap();
    let path = dir.join(cache::DB_FILE);
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "journal_mode", "WAL").unwrap();
    db.execute_batch("CREATE TABLE image (key BLOB PRIMARY KEY, bytes BLOB NOT NULL, touched INTEGER NOT NULL) WITHOUT ROWID;").unwrap();
    drop(db);

    let before = fs::read(&path).unwrap();
    assert!(cache_overview::read(Some(root.path())).ordinary.is_none());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(
        fs::read_dir(dir).unwrap().count(),
        1,
        "只读查看不应建立 SQLite 日志边车"
    );
}

#[test]
fn cache_overview_pages_and_filters_without_loading_image_bytes() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("cache");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(cache::DB_FILE);
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE image (key BLOB PRIMARY KEY, bytes BLOB NOT NULL, touched INTEGER NOT NULL) WITHOUT ROWID;").unwrap();
    for n in 1..=25u8 {
        db.execute(
            "INSERT INTO image VALUES (?1, ?2, ?3)",
            params![[n; 32].as_slice(), vec![n; usize::from(n)], i64::from(n)],
        )
        .unwrap();
    }
    let mut query = cache_overview::Query::page(5);
    query.min_bytes = Some(20);
    query.sort = cache_overview::SortField::Size;
    query.descending = true;
    let page = cache_overview::read_page(Some(root.path()), false, &query).unwrap();
    assert_eq!((page.count, page.matched, page.recent.len()), (25, 6, 5));
    assert_eq!(page.recent[0].bytes, 25);
    assert!(page.has_more);
}

#[test]
fn cache_overview_distinguishes_missing_stores_from_unreadable_without_creating_them() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("cache");
    let missing = cache_overview::read(Some(root.path()));
    assert_eq!(missing.ordinary.unwrap().count, 0);
    assert_eq!(missing.originals.unwrap().count, 0);
    assert!(!dir.exists());

    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(cache::DB_FILE), b"not sqlite").unwrap();
    let broken_db = cache_overview::read(Some(root.path()));
    assert!(broken_db.ordinary.is_none());
    assert_eq!(broken_db.originals.unwrap().count, 0);
    assert!(!dir.join(archive::DIRECTORY).exists());
    fs::write(dir.join(archive::DIRECTORY), b"not a directory").unwrap();
    assert!(cache_overview::read(Some(root.path())).originals.is_none());
}
