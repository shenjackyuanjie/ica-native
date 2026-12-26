//! 聊天图片的二级缓存。只保存通过图片校验的编码字节，不保存 URL 或账号明文。

#[cfg(test)]
#[path = "tests/cache.rs"]
mod tests;

use std::{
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
pub const DB_FILE: &str = "chat-images.sqlite3";
const DISK_BYTES: i64 = 1024 * 1024 * 1024;
const DISK_ENTRIES: i64 = 4096;
static CACHE: OnceLock<Option<Mutex<Cache>>> = OnceLock::new();
static BACKGROUND: OnceLock<mpsc::SyncSender<(Key, Arc<[u8]>)>> = OnceLock::new();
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
        ) WITHOUT ROWID;",
        )?;
        Ok(Self {
            db,
            max_bytes,
            max_entries,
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

    fn remove(&self, key: Key) {
        let _ = self
            .db
            .execute("DELETE FROM image WHERE key = ?1", [key.as_slice()]);
    }

    fn promote(&self, old: Key, stable: Key) {
        let _ = self.db.execute(
            "UPDATE OR IGNORE image SET key = ?2 WHERE key = ?1",
            params![old.as_slice(), stable.as_slice()],
        );
    }

    fn put(&mut self, key: Key, bytes: &[u8], cutoff: i64) -> rusqlite::Result<()> {
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Ok(());
        }
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM image WHERE touched < ?1", [cutoff])?;
        // 按实际编码字节和条数同时记账；回收的 SQLite 页供后续缓存复用。
        tx.execute(
            "INSERT OR REPLACE INTO image VALUES (?1, ?2, ?3)",
            params![key.as_slice(), bytes, now()],
        )?;
        let (mut total, mut count): (i64, i64) = tx.query_row(
            "SELECT coalesce(sum(length(bytes)), 0), count(*) FROM image",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if total > self.max_bytes || count > self.max_entries {
            let mut stmt =
                tx.prepare("SELECT key, length(bytes) FROM image ORDER BY touched, key")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?)))?;
            let mut victims = Vec::new();
            for row in rows {
                if total <= self.max_bytes && count <= self.max_entries {
                    break;
                }
                let (key, len) = row?;
                victims.push(key);
                total -= len;
                count -= 1;
            }
            for key in victims {
                tx.execute("DELETE FROM image WHERE key = ?1", [key])?;
            }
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
            let cache = Cache::open(&dir.join(DB_FILE), DISK_BYTES, DISK_ENTRIES).ok()?;
            let _ = cache
                .db
                .execute("DELETE FROM image WHERE touched < ?1", [cutoff()]);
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

pub fn put(key: Key, bytes: &[u8]) {
    with(|cache| {
        let _ = cache.put(key, bytes, cutoff());
    });
}

/// 把可丢弃的预览缓存写入移到独立线程，不能占用 Tokio 的图片解码 blocking 池。
/// 队列有界，磁盘跟不上时宁可跳过缓存，也不能让新图片排队等待历史缓存写完。
pub fn put_background(key: Key, bytes: Arc<[u8]>) {
    let sender = BACKGROUND.get_or_init(|| {
        let (sender, receiver): (
            mpsc::SyncSender<(Key, Arc<[u8]>)>,
            mpsc::Receiver<(Key, Arc<[u8]>)>,
        ) = mpsc::sync_channel(8);
        let _ = thread::Builder::new()
            .name("ica-image-cache".into())
            .spawn(move || {
                while let Ok((key, bytes)) = receiver.recv() {
                    let started = std::time::Instant::now();
                    put(key, &bytes);
                    tracing::debug!(
                        bytes = bytes.len(),
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        "图片预览缓存写入结束"
                    );
                }
            });
        sender
    });
    let _ = sender.try_send((key, bytes));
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
    let _ = cache.put(key, sample, i64::MIN);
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
