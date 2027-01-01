use std::{fs, io::Cursor, path::Path};

use image::{DynamicImage, ImageFormat};
use rusqlite::{Connection, params};

use crate::media::{
    archive, cache,
    cache_overview::{self, Query, SortField},
};

fn setup_db(root: &Path) -> (std::path::PathBuf, Connection) {
    let dir = root.join("cache");
    fs::create_dir(&dir).unwrap();
    let path = dir.join(cache::DB_FILE);
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE image (key BLOB PRIMARY KEY, bytes BLOB NOT NULL, touched INTEGER NOT NULL) WITHOUT ROWID;",
    ).unwrap();
    (path, db)
}

#[test]
fn cache_overview_sorts_filtered_legacy_rows_before_paging() {
    let root = tempfile::tempdir().unwrap();
    let (path, db) = setup_db(root.path());
    // 老库有来源及数字标识，但还没有 format 列。
    db.execute_batch(
        "CREATE TABLE image_info (key BLOB PRIMARY KEY, account INTEGER, room INTEGER,
         message INTEGER, source TEXT) WITHOUT ROWID;",
    )
    .unwrap();
    for (key, size) in [(0x11u8, 6), (0x22, 12), (0x33, 24), (0x44, 40)] {
        db.execute(
            "INSERT INTO image VALUES (?1, ?2, ?3)",
            params![[key; 32].as_slice(), vec![key; size], i64::from(key)],
        )
        .unwrap();
    }
    for (key, account, room, message) in [
        (0x11u8, 10, -301, 705),
        (0x22, 2, -302, 807),
        (0x33, 2, -303, 909),
    ] {
        db.execute(
            "INSERT INTO image_info VALUES (?1, ?2, ?3, ?4, 'legacy.example')",
            params![[key; 32].as_slice(), account, room, message],
        )
        .unwrap();
    }
    let before = fs::read(&path).unwrap();
    let mut query = Query {
        limit: 1,
        sort: SortField::Account,
        descending: false,
        max_bytes: Some(25),
        ..Query::default()
    };
    for (offset, size) in [(0, 12), (1, 24), (2, 6)] {
        query.offset = offset;
        let page = cache_overview::read_page(Some(root.path()), false, &query).unwrap();
        assert_eq!(
            (page.count, page.bytes, page.matched, page.matched_bytes),
            (4, 82, 3, 42)
        );
        assert_eq!(page.recent[0].bytes, size);
        assert_eq!(page.recent[0].source.as_deref(), Some("legacy.example"));
        assert!(page.recent[0].format.is_none());
    }
    query.offset = 0;
    query.source = "-301".into();
    let by_room = cache_overview::read_page(Some(root.path()), false, &query).unwrap();
    assert_eq!((by_room.matched, by_room.recent[0].message), (1, Some(705)));
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn cache_overview_counts_all_managed_originals_but_pages_only_matches() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("cache").join(archive::DIRECTORY);
    fs::create_dir_all(&dir).unwrap();
    // 概览按文件元数据统计，不需要读到可解码的图片。
    for (key, ext, size) in [("a", "png", 3), ("b", "jpg", 5), ("c", "jpg", 1)] {
        fs::write(dir.join(format!("{}.{ext}", key.repeat(64))), vec![0; size]).unwrap();
    }
    fs::write(dir.join(".ica-original-unpublished"), [0; 8]).unwrap();
    let mut query = Query {
        limit: 1,
        sort: SortField::Format,
        descending: false,
        min_bytes: Some(2),
        ..Query::default()
    };
    let first = cache_overview::read_page(Some(root.path()), true, &query).unwrap();
    assert_eq!(
        (first.count, first.bytes, first.matched, first.matched_bytes),
        (3, 9, 2, 8)
    );
    assert_eq!(first.recent[0].key, "b".repeat(64));
    query.offset = 1;
    let second = cache_overview::read_page(Some(root.path()), true, &query).unwrap();
    assert_eq!(second.recent[0].key, "a".repeat(64));
}

#[test]
fn cache_overview_distinguishes_missing_and_unreadable_without_creating_stores() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("cache");
    let query = Query::page(1);
    let read = |originals| cache_overview::read_page(Some(root.path()), originals, &query);
    assert_eq!(read(false).unwrap().count, 0);
    assert!(!dir.exists());
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(cache::DB_FILE), b"not sqlite").unwrap();
    assert!(read(false).is_none());
    assert_eq!(read(true).unwrap().count, 0);
}

#[test]
fn cache_overview_does_not_create_missing_wal_sidecars() {
    let root = tempfile::tempdir().unwrap();
    let (path, db) = setup_db(root.path());
    db.pragma_update(None, "journal_mode", "WAL").unwrap();
    drop(db);
    let before = fs::read(&path).unwrap();
    assert!(cache_overview::read_page(Some(root.path()), false, &Query::page(1)).is_none());
    assert!(cache_overview::thumbnail(root.path(), false, &"ab".repeat(32), None).is_none());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
}

fn image_bytes(format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::new_rgba8(144, 80)
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn cache_overview_thumbnails_read_active_wal_without_touching_the_entry() {
    let root = tempfile::tempdir().unwrap();
    let (path, db) = setup_db(root.path());
    db.pragma_update(None, "journal_mode", "WAL").unwrap();
    db.execute_batch("CREATE TABLE image_meta (id INTEGER);")
        .unwrap();
    let key = [0xabu8; 32];
    let bytes = image_bytes(ImageFormat::Png);
    db.execute(
        "INSERT INTO image VALUES (?1, ?2, 17)",
        params![key.as_slice(), bytes],
    )
    .unwrap();
    let wal_path = path.with_file_name(format!("{}-wal", cache::DB_FILE));
    let before = fs::read(&wal_path).unwrap();
    let view =
        cache_overview::thumbnail(root.path(), false, &hex::encode_upper(key), None).unwrap();
    assert_eq!(view.size(), (72, 40));
    assert_eq!(
        db.query_row("SELECT touched FROM image", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        17
    );
    assert_eq!(fs::read(wal_path).unwrap(), before);
}

#[test]
fn cache_overview_original_thumbnails_reject_path_escape_and_oversized_images() {
    let root = tempfile::tempdir().unwrap();
    let cache = root.path().join("cache");
    let dir = cache.join(archive::DIRECTORY);
    fs::create_dir_all(&dir).unwrap();
    let key = "ab".repeat(32);
    let bytes = image_bytes(ImageFormat::Png);
    let file = dir.join(format!("{key}.png"));
    fs::write(&file, &bytes).unwrap();
    fs::write(cache.join(format!("{key}.png")), &bytes).unwrap();
    let preview =
        |key: &str, format: &str| cache_overview::thumbnail(root.path(), true, key, Some(format));
    assert_eq!(preview(&key, "PNG").unwrap().size(), (72, 40));
    assert!(preview(&format!("../{key}"), "PNG").is_none());

    // 保留小 PNG 的合法内容，但让整个文件超出编码大小预算。
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(40 << 20)
        .unwrap();
    assert!(preview(&key, "PNG").is_none());

    // 只放大 GIF 画布声明，编码数据仍很小，却不能分配像素缓冲区。
    let mut gif = image_bytes(ImageFormat::Gif);
    gif[6..10].copy_from_slice(&[0, 16, 0, 16]);
    fs::write(dir.join(format!("{key}.gif")), gif).unwrap();
    assert!(preview(&key, "GIF").is_none());

    #[cfg(unix)]
    {
        let linked_key = "cd".repeat(32);
        std::os::unix::fs::symlink(
            cache.join(format!("{key}.png")),
            dir.join(format!("{linked_key}.png")),
        )
        .unwrap();
        assert!(preview(&linked_key, "PNG").is_none());
    }
}
