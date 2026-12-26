//! 聊天图片的二级缓存。只保存通过图片校验的编码字节，不保存 URL 或账号明文。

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
    total_bytes: i64,
    entry_count: i64,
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
        let meta: Option<(i64, i64)> = db
            .query_row(
                "SELECT total_bytes, entry_count FROM image_meta WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (total_bytes, entry_count) = if let Some(meta) = meta {
            meta
        } else {
            let totals = db.query_row(
                "SELECT coalesce(sum(length(bytes)), 0), count(*) FROM image",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            db.execute(
                "INSERT INTO image_meta(id, total_bytes, entry_count) VALUES (1, ?1, ?2)",
                params![totals.0, totals.1],
            )?;
            totals
        };
        Ok(Self {
            db,
            max_bytes,
            max_entries,
            total_bytes,
            entry_count,
        })
    }

    fn get(&self, key: Key, limit: usize, cutoff: i64) -> rusqlite::Result<Option<Vec<u8>>> {
        let bytes = self
            .db
            .query_row(
                "SELECT bytes FROM image WHERE key = ?1 AND length(bytes) BETWEEN 1 AND ?2 AND touched >= ?3",
                params![
                    key.as_slice(),
                    i64::try_from(limit.min(MAX_IMAGE_BYTES)).unwrap(),
                    cutoff,
                ],
                |row| row.get(0),
            )
            .optional()?;
        if bytes.is_some() {
            let _ = self.db.execute(
                "UPDATE image SET touched = ?2 WHERE key = ?1",
                params![key.as_slice(), now()],
            );
        }
        Ok(bytes)
    }

    fn remove(&mut self, key: Key) {
        let Ok(length) = self.db.query_row(
            "SELECT length(bytes) FROM image WHERE key = ?1",
            [key.as_slice()],
            |row| row.get::<_, i64>(0),
        ) else {
            return;
        };
        if self
            .db
            .execute("DELETE FROM image WHERE key = ?1", [key.as_slice()])
            .is_ok()
        {
            let _ = self
                .db
                .execute("DELETE FROM image_info WHERE key = ?1", [key.as_slice()]);
            self.total_bytes -= length;
            self.entry_count -= 1;
            let _ = self.db.execute(
                "UPDATE image_meta SET total_bytes = ?1, entry_count = ?2 WHERE id = 1",
                params![self.total_bytes, self.entry_count],
            );
        }
    }

    fn promote(&self, old: Key, stable: Key) {
        let _ = self.db.execute(
            "UPDATE OR IGNORE image SET key = ?2 WHERE key = ?1",
            params![old.as_slice(), stable.as_slice()],
        );
        let _ = self.db.execute(
            "UPDATE OR IGNORE image_info SET key = ?2 WHERE key = ?1",
            params![old.as_slice(), stable.as_slice()],
        );
    }

    fn put(&mut self, key: Key, bytes: &[u8], cutoff: i64, meta: &Meta) -> rusqlite::Result<()> {
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Ok(());
        }
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let expired = tx
            .prepare(
                "SELECT key, length(bytes) FROM image WHERE touched < ?1 ORDER BY touched, key",
            )?
            .query_map([cutoff], |row| {
                Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut total_bytes = self.total_bytes;
        let mut entry_count = self.entry_count;
        for (expired_key, length) in expired {
            tx.execute("DELETE FROM image WHERE key = ?1", [expired_key.as_slice()])?;
            tx.execute(
                "DELETE FROM image_info WHERE key = ?1",
                [expired_key.as_slice()],
            )?;
            total_bytes -= length;
            entry_count -= 1;
        }
        let previous_length: Option<i64> = tx
            .query_row(
                "SELECT length(bytes) FROM image WHERE key = ?1",
                [key.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        // 按实际编码字节和条数增量记账，避免每次写入扫描整张图片表。
        tx.execute(
            "INSERT OR REPLACE INTO image VALUES (?1, ?2, ?3)",
            params![key.as_slice(), bytes, now()],
        )?;
        if let Some(previous_length) = previous_length {
            total_bytes += i64::try_from(bytes.len()).unwrap() - previous_length;
        } else {
            total_bytes += i64::try_from(bytes.len()).unwrap();
            entry_count += 1;
        }
        while total_bytes > self.max_bytes || entry_count > self.max_entries {
            let Some((victim, length)) = tx
                .query_row(
                    "SELECT key, length(bytes) FROM image ORDER BY touched, key LIMIT 1",
                    [],
                    |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, i64>(1)?)),
                )
                .optional()?
            else {
                break;
            };
            tx.execute("DELETE FROM image WHERE key = ?1", [victim.as_slice()])?;
            tx.execute("DELETE FROM image_info WHERE key = ?1", [victim.as_slice()])?;
            total_bytes -= length;
            entry_count -= 1;
        }
        tx.execute(
            "UPDATE image_meta SET total_bytes = ?1, entry_count = ?2 WHERE id = 1",
            params![total_bytes, entry_count],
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
        tx.commit()?;
        self.total_bytes = total_bytes;
        self.entry_count = entry_count;
        Ok(())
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
            if let Ok(tx) = cache.db.transaction() {
                let _ = tx.execute(
                    "DELETE FROM image_info WHERE key IN (SELECT key FROM image WHERE touched < ?1)",
                    [cutoff()],
                );
                let _ = tx.execute("DELETE FROM image WHERE touched < ?1", [cutoff()]);
                let _ = tx.execute(
                    "UPDATE image_meta SET total_bytes = coalesce((SELECT sum(length(bytes)) FROM image), 0), entry_count = (SELECT count(*) FROM image) WHERE id = 1",
                    [],
                );
                let _ = tx.commit();
            }
            if let Ok((total_bytes, entry_count)) = cache.db.query_row(
                "SELECT total_bytes, entry_count FROM image_meta WHERE id = 1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            ) {
                cache.total_bytes = total_bytes;
                cache.entry_count = entry_count;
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
    with(|cache| cache.remove(key));
}

pub fn promote(old: Key, stable: Key) {
    with(|cache| cache.promote(old, stable));
}

/// 把可丢弃的预览缓存写入移到独立线程，不能占用 Tokio 的图片解码 blocking 池。
/// 队列有界，磁盘跟不上时宁可跳过缓存，也不能让新图片排队等待历史缓存写完。
pub fn put_background(key: Key, bytes: Arc<[u8]>, meta: Meta) {
    let background = BACKGROUND.get_or_init(|| {
        let (sender, receiver): (
            mpsc::SyncSender<(Key, Arc<[u8]>, Meta)>,
            mpsc::Receiver<(Key, Arc<[u8]>, Meta)>,
        ) = mpsc::sync_channel(8);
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
                    if meta.width.is_none() || meta.height.is_none() {
                        if let Ok(reader) =
                            image::ImageReader::new(std::io::Cursor::new(bytes.as_ref()))
                                .with_guessed_format()
                        {
                            if let Ok((width, height)) = reader.into_dimensions() {
                                meta.width = Some(width);
                                meta.height = Some(height);
                            }
                        }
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
        .ok()
        .is_some_and(|mut queued| queued.insert(key));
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
