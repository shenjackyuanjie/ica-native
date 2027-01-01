//! 聊天图片的二级缓存。图片内容和按键记录的来源元数据分开保存。

pub mod shared;

#[cfg(test)]
#[path = "tests/cache.rs"]
mod tests;

use std::{
    collections::HashSet,
    path::Path,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicI64, Ordering},
        mpsc,
    },
    thread,
};

use ica_config::cpui::Reading;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::model::MAX_IMAGE_BYTES;

pub type Key = [u8; 32];
type CacheWrite = (Key, Arc<[u8]>, Meta);

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub account: Option<i64>,
    pub room: Option<i64>,
    pub message: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub source: Option<String>,
}
pub const DB_FILE: &str = "chat-images.sqlite3";
const DISK_BYTES: i64 = 1024 * 1024 * 1024;
const DISK_ENTRIES: i64 = 4096;
static CACHE: OnceLock<Option<Mutex<Cache>>> = OnceLock::new();
struct Background {
    sender: mpsc::SyncSender<(Key, Arc<[u8]>, Meta)>,
    queued: Arc<Mutex<HashSet<Key>>>,
}

static BACKGROUND: OnceLock<Background> = OnceLock::new();
static RETENTION_DAYS: AtomicI64 = AtomicI64::new(Reading::DEFAULT_CHAT_IMAGE_CACHE_DAYS);

pub fn set_retention(days: i64) {
    RETENTION_DAYS.store(days, Ordering::Relaxed);
}

fn cutoff() -> i64 {
    const DAY_MICROS: i64 = 24 * 60 * 60 * 1_000_000;
    now() - RETENTION_DAYS.load(Ordering::Relaxed) * DAY_MICROS
}

struct Cache {
    db: Connection,
    max_bytes: i64,
    max_entries: i64,
}

impl Cache {
    fn open(path: &Path, max_bytes: i64, max_entries: i64) -> rusqlite::Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_millis(250))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS image (
            key BLOB PRIMARY KEY, bytes BLOB NOT NULL, touched INTEGER NOT NULL
        ) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS image_touched_idx ON image(touched, key);
        CREATE TABLE IF NOT EXISTS image_meta (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            total_bytes INTEGER NOT NULL,
            entry_count INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS image_info (
            key BLOB PRIMARY KEY,
            account INTEGER,
            room INTEGER,
            message INTEGER,
            width INTEGER,
            height INTEGER,
            source TEXT,
            format TEXT
        ) WITHOUT ROWID;",
        )?;
        // 旧缓存的 image_info 只有来源和尺寸；增量迁移不重写图片 BLOB。
        let _ = db.execute("ALTER TABLE image_info ADD COLUMN format TEXT", []);
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        shared::init(&db)?;
        db.execute("INSERT OR IGNORE INTO image_meta(id,total_bytes,entry_count) SELECT 1,
            coalesce(sum(length(bytes)),0)+(SELECT coalesce(sum(length(bytes)),0) FROM image_shared),count(*)
            FROM image WHERE NOT EXISTS (SELECT 1 FROM image_meta WHERE id=1)", [])?;
        Ok(Self {
            db,
            max_bytes,
            max_entries,
        })
    }

    fn get(&self, key: Key, limit: usize, cutoff: i64) -> rusqlite::Result<Option<Vec<u8>>> {
        let bytes = shared::read(
            &self.db,
            &key,
            i64::try_from(limit.min(MAX_IMAGE_BYTES)).unwrap(),
            cutoff,
        )?;
        if bytes.is_some() {
            let _ = self.db.execute(
                "UPDATE image SET touched = ?2 WHERE key = ?1",
                params![key.as_slice(), now()],
            );
        }
        Ok(bytes)
    }

    fn delete(db: &Connection, key: &Key) -> rusqlite::Result<()> {
        let length: Option<i64> = db
            .query_row(
                "DELETE FROM image WHERE key=?1 RETURNING length(bytes)",
                [key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(length) = length {
            let released = length + shared::unlink(db, key)?;
            db.execute("DELETE FROM image_info WHERE key=?1", [key])?;
            db.execute("UPDATE image_meta SET total_bytes=total_bytes-?1, entry_count=entry_count-1 WHERE id=1", [released])?;
        }
        Ok(())
    }

    fn expire(db: &Connection, cutoff: i64) -> rusqlite::Result<()> {
        let keys = db
            .prepare("SELECT key FROM image WHERE touched < ?1")?
            .query_map([cutoff], |r| r.get::<_, Key>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for key in keys {
            Self::delete(db, &key)?;
        }
        Ok(())
    }

    fn remove(&mut self, key: Key) -> rusqlite::Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        Self::delete(&tx, &key)?;
        tx.commit()
    }

    fn promote(&self, old: Key, stable: Key) -> rusqlite::Result<()> {
        let tx = self.db.unchecked_transaction()?;
        let keys = params![old, stable];
        if tx.execute("UPDATE OR IGNORE image SET key=?2 WHERE key=?1", keys)? != 0 {
            tx.execute("UPDATE image_ref SET key=?2 WHERE key=?1", keys)?;
            tx.execute("UPDATE image_info SET key=?2 WHERE key=?1", keys)?;
        }
        tx.commit()
    }

    fn put(&mut self, key: Key, bytes: &[u8], cutoff: i64, meta: &Meta) -> rusqlite::Result<()> {
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Ok(());
        }
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        Self::expire(&tx, cutoff)?;
        // 手动合并使用独立连接，所有增减都在同一个写事务内以数据库计数为准。
        Self::delete(&tx, &key)?;
        tx.execute(
            "INSERT INTO image VALUES (?1,?2,?3)",
            params![key, bytes, now()],
        )?;
        tx.execute(
            "UPDATE image_meta SET total_bytes=total_bytes+?1, entry_count=entry_count+1 WHERE id=1",
            [bytes.len() as i64],
        )?;
        let format = image::guess_format(bytes)
            .ok()
            .map(|format| format!("{format:?}"));
        tx.execute(
            "INSERT OR REPLACE INTO image_info(key, account, room, message, width, height, source, format)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                key.as_slice(),
                meta.account,
                meta.room,
                meta.message.and_then(|value| i64::try_from(value).ok()),
                meta.width.map(i64::from),
                meta.height.map(i64::from),
                meta.source.as_deref(),
                format.as_deref(),
            ],
        )?;
        while tx.query_row(
            "SELECT total_bytes>?1 OR entry_count>?2 FROM image_meta WHERE id=1",
            params![self.max_bytes, self.max_entries],
            |r| r.get::<_, bool>(0),
        )? {
            let victim = tx.query_row(
                "SELECT key FROM image ORDER BY touched,key LIMIT 1",
                [],
                |r| r.get::<_, Key>(0),
            )?;
            Self::delete(&tx, &victim)?;
        }
        tx.commit()
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_micros()
}

fn with<T>(f: impl FnOnce(&mut Cache) -> T) -> Option<T> {
    if cfg!(test) {
        return None;
    }
    let cache = CACHE
        .get_or_init(|| {
            let data = ica_config::paths::DataPaths::current();
            let dir = data.root()?.join("cache");
            std::fs::create_dir_all(&dir).ok()?;
            let mut cache = Cache::open(&dir.join(DB_FILE), DISK_BYTES, DISK_ENTRIES).ok()?;
            // 同时处理旧库计数和已共享内容；失败时回滚整个过期清理。
            if let Ok(tx) = cache
                .db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                && Cache::expire(&tx, cutoff()).is_ok()
                && tx
                    .execute(
                        "UPDATE image_meta SET
                        total_bytes=coalesce((SELECT sum(length(bytes)) FROM image),0)
                            +coalesce((SELECT sum(length(bytes)) FROM image_shared),0),
                        entry_count=(SELECT count(*) FROM image) WHERE id=1",
                        [],
                    )
                    .is_ok()
            {
                let _ = tx.commit();
            }
            Some(Mutex::new(cache))
        })
        .as_ref()?;
    cache.lock().ok().map(|mut cache| f(&mut cache))
}

pub fn get(key: Key, limit: usize) -> Option<Vec<u8>> {
    with(|cache| cache.get(key, limit, cutoff()).ok().flatten()).flatten()
}

pub fn remove(key: Key) {
    let _ = with(|cache| cache.remove(key));
}

pub fn promote(old: Key, stable: Key) {
    let _ = with(|cache| cache.promote(old, stable));
}

/// 把可丢弃的预览缓存写入移到独立线程，不能占用 Tokio 的图片解码 blocking 池。
/// 队列有界，磁盘跟不上时宁可跳过缓存，也不能让新图片排队等待历史缓存写完。
pub fn put_background(key: Key, bytes: Arc<[u8]>, meta: Meta) {
    let background = BACKGROUND.get_or_init(|| {
        let (sender, receiver): (mpsc::SyncSender<CacheWrite>, mpsc::Receiver<CacheWrite>) =
            mpsc::sync_channel(8);
        let queued = Arc::new(Mutex::new(HashSet::new()));
        let worker_queued = Arc::clone(&queued);
        let _ = thread::Builder::new()
            .name("ica-image-cache".into())
            .spawn(move || {
                while let Ok((key, bytes, meta)) = receiver.recv() {
                    if let Ok(mut queued) = worker_queued.lock() {
                        queued.remove(&key);
                    }
                    let started = std::time::Instant::now();
                    let mut meta = meta;
                    if (meta.width.is_none() || meta.height.is_none())
                        && let Ok(reader) =
                            image::ImageReader::new(std::io::Cursor::new(bytes.as_ref()))
                                .with_guessed_format()
                        && let Ok((width, height)) = reader.into_dimensions()
                    {
                        meta.width = Some(width);
                        meta.height = Some(height);
                    }
                    with(|cache| {
                        let _ = cache.put(key, &bytes, cutoff(), &meta);
                    });
                    tracing::debug!(
                        bytes = bytes.len(),
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "图片预览缓存写入结束"
                    );
                }
            });
        Background { sender, queued }
    });
    let accepted = background
        .queued
        .lock()
        .is_ok_and(|mut queued| queued.insert(key));
    if accepted
        && background.sender.try_send((key, bytes, meta)).is_err()
        && let Ok(mut queued) = background.queued.lock()
    {
        queued.remove(&key);
    }
}

fn get_demo(root: &Path, room: i64, sample: &[u8]) -> Option<Vec<u8>> {
    std::fs::create_dir_all(root).ok()?;
    let mut cache = Cache::open(
        &root.join("offline-chat-images.sqlite3"),
        DISK_BYTES,
        DISK_ENTRIES,
    )
    .ok()?;
    let mut digest = Sha256::new();
    digest.update(room.to_le_bytes());
    digest.update(sample);
    let key = Key::from(digest.finalize());
    if let Some(bytes) = cache.get(key, MAX_IMAGE_BYTES, i64::MIN).ok().flatten()
        && bytes == sample
    {
        return Some(bytes);
    }
    let _ = cache.put(key, sample, i64::MIN, &Meta::default());
    None
}

/// 同一个 SQLite 缓存实现，演示模式另开库，不接触连接模式的缓存。
pub fn demo(room: i64, sample: &'static [u8]) -> (Arc<[u8]>, bool) {
    if cfg!(test) {
        return (sample.into(), false);
    }
    let paths = ica_config::paths::DataPaths::current();
    match paths
        .root()
        .and_then(|root| get_demo(&root.join("cache"), room, sample))
    {
        Some(bytes) => (bytes.into(), true),
        None => (sample.into(), false),
    }
}
