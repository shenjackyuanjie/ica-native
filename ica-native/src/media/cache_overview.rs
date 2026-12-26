//! 只读快照。不经过会初始化、续期或淘汰缓存的加载路径。

use std::{
    cmp::Reverse,
    fs,
    io::{self, Read},
    path::Path,
    time::Duration,
};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension, config::DbConfig};

use super::{archive, cache};

const RECENT: usize = 20;

#[derive(Default)]
pub struct Snapshot {
    pub ordinary: Option<Inventory>,
    pub originals: Option<Inventory>,
}

/// 汇总覆盖仍留在磁盘上的全部条目，明细仅保留最近项。没有数据时返回零值，不可读则为 None。
#[derive(Default)]
pub struct Inventory {
    pub count: usize,
    pub bytes: u64,
    pub recent: Vec<Entry>,
}

#[derive(Default)]
pub struct Entry {
    pub bytes: u64,
    pub time: Option<DateTime<Utc>>,
    pub format: Option<&'static str>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub account: Option<i64>,
    pub room: Option<i64>,
    pub message: Option<u64>,
    pub source: Option<String>,
}

pub fn read(root: Option<&Path>) -> Snapshot {
    let Some(root) = root else {
        return Snapshot::default();
    };
    let dir = root.join("cache");
    // 父路径不是目录时检查子项也可能返回 NotFound。逐层区分缺失和不可读。
    for directory in [root, &dir] {
        match directory_exists(directory) {
            Ok(true) => {}
            Ok(false) => {
                return Snapshot {
                    ordinary: Some(Inventory::default()),
                    originals: Some(Inventory::default()),
                };
            }
            Err(_) => return Snapshot::default(),
        }
    }
    Snapshot {
        ordinary: ordinary(&dir.join(cache::DB_FILE)),
        originals: originals(&dir.join(archive::DIRECTORY)).ok(),
    }
}

/// 只把真正缺失的路径视为空。其余错误保留为不可读，且不把路径或底层错误带回界面。
fn existing(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn directory_exists(path: &Path) -> io::Result<bool> {
    let Some(meta) = existing(path)? else {
        return Ok(false);
    };
    // 数据根可以指向目录链接，缓存仓库内的单个文件则仍不跟随链接。
    if meta.is_dir() || fs::metadata(path)?.is_dir() {
        Ok(true)
    } else {
        Err(io::ErrorKind::NotADirectory.into())
    }
}

fn ordinary(path: &Path) -> Option<Inventory> {
    let Some(meta) = existing(path).ok()? else {
        return Some(Inventory::default());
    };
    if !meta.is_file() || !uses_supported_log(path).ok()? {
        return None;
    }
    query(path).ok()
}

fn uses_supported_log(path: &Path) -> io::Result<bool> {
    // 自己的缓存使用 WAL；外部任意 SQLite 文件仍保持 fail-closed，避免只读查看时创建边车。
    let mut header = [0; 20];
    fs::File::open(path)?.read_exact(&mut header)?;
    if !header.starts_with(b"SQLite format 3\0") {
        return Ok(false);
    }
    if header[18..] == [1, 1] {
        return Ok(existing(&path.with_file_name(format!("{}-wal", cache::DB_FILE)))?.is_none());
    }
    if header[18..] != [2, 2] {
        return Ok(false);
    }
    // 没有现成 WAL 边车时不要为了只读概览主动打开 WAL 数据库，避免 SQLite 创建边车。
    if existing(&path.with_file_name(format!("{}-wal", cache::DB_FILE)))?.is_none() {
        return Ok(false);
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| io::ErrorKind::InvalidData)?;
    let marker = db
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'image_meta'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()
        .map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(marker.is_some())
}

fn query(path: &Path) -> rusqlite::Result<Inventory> {
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(250))?;
    // 即使有外部进程在检查文件头之后切换日志模式，也不执行关闭检查点或写共享内存文件。
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    // 排序的临时数据留在内存。
    db.execute_batch("PRAGMA temp_store = MEMORY;")?;
    let tx = db.transaction()?;
    let (count, bytes): (i64, i64) = tx.query_row(
        "SELECT count(*), coalesce(sum(length(bytes)), 0) FROM image",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let has_info = tx
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'image_info'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    let recent = if has_info {
        tx.prepare(
            "SELECT length(i.bytes), i.touched, info.width, info.height, info.account,
                    info.room, info.message, info.source
             FROM image i LEFT JOIN image_info info ON info.key = i.key
             ORDER BY i.touched DESC LIMIT ?1",
        )?
        .query_map([RECENT as i64], |row| {
            Ok(Entry {
                bytes: row.get::<_, i64>(0)? as u64,
                time: DateTime::from_timestamp_micros(row.get(1)?),
                format: None,
                width: row.get::<_, Option<i64>>(2)?.map(|v| v as u32),
                height: row.get::<_, Option<i64>>(3)?.map(|v| v as u32),
                account: row.get(4)?,
                room: row.get(5)?,
                message: row.get::<_, Option<i64>>(6)?.map(|v| v as u64),
                source: row.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?
    } else {
        tx.prepare("SELECT length(bytes), touched FROM image ORDER BY touched DESC LIMIT ?1")?
            .query_map([RECENT as i64], |row| {
                Ok(Entry {
                    bytes: row.get::<_, i64>(0)? as u64,
                    time: DateTime::from_timestamp_micros(row.get(1)?),
                    ..Entry::default()
                })
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    tx.commit()?;
    Ok(Inventory {
        count: count as usize,
        bytes: bytes as u64,
        recent,
    })
}

fn originals(path: &Path) -> io::Result<Inventory> {
    let mut inventory = Inventory::default();
    if !directory_exists(path)? {
        return Ok(inventory);
    }
    for entry in fs::read_dir(path)? {
        let path = entry?.path();
        let Some(format) = archive::managed_format(&path) else {
            continue;
        };
        let meta = path.symlink_metadata()?;
        if meta.is_file() {
            let bytes = meta.len();
            inventory.count += 1;
            inventory.bytes = inventory.bytes.saturating_add(bytes);
            inventory.recent.push(Entry {
                bytes,
                time: meta.modified().ok().map(DateTime::from),
                format: Some(format),
                ..Entry::default()
            });
        }
    }
    inventory
        .recent
        .sort_unstable_by_key(|entry| Reverse(entry.time));
    inventory.recent.truncate(RECENT);
    Ok(inventory)
}
