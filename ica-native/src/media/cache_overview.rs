//! 聊天图片缓存的只读分页查询和低成本元数据修复。

use std::{
    fs,
    io::{self, Read},
    path::Path,
    time::Duration,
};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension, ToSql, config::DbConfig, params};

use super::{archive, cache};

pub const DEFAULT_PAGE_SIZE: usize = 50;
pub const MAX_PAGE_SIZE: usize = 4096;
#[cfg(test)]
const LEGACY_PAGE_SIZE: usize = 20;

#[derive(Default)]
pub struct Snapshot {
    pub ordinary: Option<Inventory>,
    pub originals: Option<Inventory>,
}

/// 页面汇总和当前页。count/bytes 是整个数据库，matched_* 是筛选结果。
#[derive(Default)]
pub struct Inventory {
    pub count: usize,
    pub bytes: u64,
    pub matched: usize,
    pub matched_bytes: u64,
    pub recent: Vec<Entry>,
    pub has_more: bool,
    pub database_bytes: u64,
    pub wal_bytes: u64,
    pub journal_mode: Option<String>,
}

#[derive(Default)]
pub struct Entry {
    pub key: String,
    pub bytes: u64,
    pub time: Option<DateTime<Utc>>,
    pub format: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub account: Option<i64>,
    pub room: Option<i64>,
    pub message: Option<u64>,
    pub source: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortField {
    #[default]
    Recent,
    Size,
    Width,
    Height,
    Source,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub offset: usize,
    pub limit: usize,
    pub sort: SortField,
    pub descending: bool,
    pub min_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
    pub min_width: Option<u32>,
    pub max_width: Option<u32>,
    pub min_height: Option<u32>,
    pub max_height: Option<u32>,
    pub source: String,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: 0,
            sort: SortField::Recent,
            descending: true,
            min_bytes: None,
            max_bytes: None,
            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            source: String::new(),
        }
    }
}

impl Query {
    pub fn page(limit: usize) -> Self {
        Self {
            limit: limit.clamp(1, MAX_PAGE_SIZE),
            ..Self::default()
        }
    }
}

/// 保留旧入口，给只读测试和其它调用方提供固定的首屏快照。
#[cfg(test)]
pub fn read(root: Option<&Path>) -> Snapshot {
    read_with_query(root, Query::page(LEGACY_PAGE_SIZE))
}

pub fn read_with_query(root: Option<&Path>, query: Query) -> Snapshot {
    Snapshot {
        ordinary: read_page(root, false, &query),
        originals: read_page(root, true, &query),
    }
}

pub fn read_page(root: Option<&Path>, is_originals: bool, query: &Query) -> Option<Inventory> {
    let root = root?;
    let dir = root.join("cache");
    if !directory_exists(root).ok()? || !directory_exists(&dir).ok()? {
        return Some(Inventory::default());
    }
    if is_originals {
        return originals(&dir.join(archive::DIRECTORY), query).ok();
    }
    let path = dir.join(cache::DB_FILE);
    let meta = existing(&path).ok()??;
    if !meta.is_file() || !uses_supported_log(&path).ok()? {
        return None;
    }
    query_db(&path, query).ok()
}

/// 只读取图片编码头，不解码像素；用于补齐旧缓存或写入时遗漏的尺寸/格式。
pub fn refresh_metadata(root: Option<&Path>) -> usize {
    let Some(root) = root else {
        return 0;
    };
    let path = root.join("cache").join(cache::DB_FILE);
    if !existing(&path)
        .ok()
        .flatten()
        .is_some_and(|meta| meta.is_file())
        || !uses_supported_log(&path).unwrap_or(false)
    {
        return 0;
    }
    let Ok(mut db) = Connection::open(&path) else {
        return 0;
    };
    let _ = db.execute_batch(
        "CREATE TABLE IF NOT EXISTS image_info (
            key BLOB PRIMARY KEY, account INTEGER, room INTEGER, message INTEGER,
            width INTEGER, height INTEGER, source TEXT, format TEXT
        ) WITHOUT ROWID;",
    );
    let _ = db.execute("ALTER TABLE image_info ADD COLUMN format TEXT", []);
    let Ok(mut statement) = db.prepare(
        "SELECT i.key, i.bytes FROM image i
         LEFT JOIN image_info info ON info.key = i.key
         WHERE info.width IS NULL OR info.height IS NULL OR info.format IS NULL",
    ) else {
        return 0;
    };
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .ok()
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>().ok());
    let Some(rows) = rows else {
        return 0;
    };
    let mut updates = Vec::new();
    for (key, bytes) in rows {
        let Ok(reader) =
            image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()
        else {
            continue;
        };
        let dimensions = reader.into_dimensions().ok();
        let format = image::guess_format(&bytes)
            .ok()
            .map(|format| format!("{format:?}"));
        if dimensions.is_some() || format.is_some() {
            updates.push((key, dimensions, format));
        }
    }
    drop(statement);
    let Ok(tx) = db.transaction() else {
        return 0;
    };
    let mut changed = 0;
    for (key, dimensions, format) in updates {
        let result = tx.execute(
            "INSERT INTO image_info(key, width, height, format)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
               width = coalesce(excluded.width, image_info.width),
               height = coalesce(excluded.height, image_info.height),
               format = coalesce(excluded.format, image_info.format)",
            params![
                key.as_slice(),
                dimensions.map(|(width, _)| i64::from(width)),
                dimensions.map(|(_, height)| i64::from(height)),
                format.as_deref(),
            ],
        );
        if result.is_ok() {
            changed += 1;
        }
    }
    let _ = tx.commit();
    changed
}

fn query_db(path: &Path, query: &Query) -> rusqlite::Result<Inventory> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(250))?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    db.execute_batch("PRAGMA temp_store = MEMORY;")?;
    let has_info = db
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'image_info'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    let (join, width, height, source, format, account, room, message) = if has_info {
        (
            "LEFT JOIN image_info info ON info.key = i.key",
            "info.width",
            "info.height",
            "coalesce(info.source, '')",
            "info.format",
            "info.account",
            "info.room",
            "info.message",
        )
    } else {
        ("", "NULL", "NULL", "''", "NULL", "NULL", "NULL", "NULL")
    };
    let where_clause = format!(
        "WHERE (?1 IS NULL OR length(i.bytes) >= ?1)
         AND (?2 IS NULL OR length(i.bytes) <= ?2)
         AND (?3 IS NULL OR {width} >= ?3)
         AND (?4 IS NULL OR {width} <= ?4)
         AND (?5 IS NULL OR {height} >= ?5)
         AND (?6 IS NULL OR {height} <= ?6)
         AND (?7 = '' OR {source} LIKE ?7)"
    );
    let source_filter = if query.source.trim().is_empty() {
        String::new()
    } else {
        format!("%{}%", query.source.trim())
    };
    let values: [Option<i64>; 6] = [
        query.min_bytes.and_then(|v| i64::try_from(v).ok()),
        query.max_bytes.and_then(|v| i64::try_from(v).ok()),
        query.min_width.map(i64::from),
        query.max_width.map(i64::from),
        query.min_height.map(i64::from),
        query.max_height.map(i64::from),
    ];
    let filter_params: Vec<&dyn ToSql> = values
        .iter()
        .map(|value| value as &dyn ToSql)
        .chain(std::iter::once(&source_filter as &dyn ToSql))
        .collect();
    let total: (i64, i64) = db.query_row(
        "SELECT count(*), coalesce(sum(length(bytes)), 0) FROM image",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let matched: (i64, i64) = db.query_row(
        &format!(
            "SELECT count(*), coalesce(sum(length(i.bytes)), 0) FROM image i {join} {where_clause}"
        ),
        rusqlite::params_from_iter(filter_params.iter().copied()),
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let order = match (query.sort, query.descending) {
        (SortField::Size, false) => "length(i.bytes) ASC, i.key ASC".to_owned(),
        (SortField::Size, true) => "length(i.bytes) DESC, i.key DESC".to_owned(),
        (SortField::Width, false) => format!("{width} ASC, i.key ASC"),
        (SortField::Width, true) => format!("{width} DESC, i.key DESC"),
        (SortField::Height, false) => format!("{height} ASC, i.key ASC"),
        (SortField::Height, true) => format!("{height} DESC, i.key DESC"),
        (SortField::Source, false) => format!("{source} ASC, i.key ASC"),
        (SortField::Source, true) => format!("{source} DESC, i.key DESC"),
        (SortField::Recent, false) => "i.touched ASC, i.key ASC".to_owned(),
        (SortField::Recent, true) => "i.touched DESC, i.key DESC".to_owned(),
    };
    let limit = i64::try_from(query.limit.clamp(1, MAX_PAGE_SIZE)).unwrap();
    let offset = i64::try_from(query.offset).unwrap_or(i64::MAX);
    let mut statement = db.prepare(&format!(
        "SELECT hex(i.key), length(i.bytes), i.touched, {width}, {height},
                {account}, {room}, {message}, {source}, {format}
         FROM image i {join} {where_clause}
         ORDER BY {order} LIMIT ?8 OFFSET ?9"
    ))?;
    let mut values = values;
    let mut params: Vec<&dyn ToSql> = values
        .iter_mut()
        .map(|value| value as &dyn ToSql)
        .chain(std::iter::once(&source_filter as &dyn ToSql))
        .collect();
    params.push(&limit);
    params.push(&offset);
    let entries = statement
        .query_map(rusqlite::params_from_iter(params.iter().copied()), |row| {
            Ok(Entry {
                key: row.get(0)?,
                bytes: row.get::<_, i64>(1)? as u64,
                time: DateTime::from_timestamp_micros(row.get(2)?),
                width: row.get::<_, Option<i64>>(3)?.map(|v| v as u32),
                height: row.get::<_, Option<i64>>(4)?.map(|v| v as u32),
                account: row.get(5)?,
                room: row.get(6)?,
                message: row.get::<_, Option<i64>>(7)?.map(|v| v as u64),
                source: row.get::<_, Option<String>>(8)?.filter(|v| !v.is_empty()),
                format: row.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let database_bytes = fs::metadata(path)
        .map(|meta| meta.len())
        .unwrap_or_default();
    let wal_bytes = fs::metadata(path.with_file_name(format!("{}-wal", cache::DB_FILE)))
        .map(|meta| meta.len())
        .unwrap_or_default();
    let journal_mode = db
        .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
        .ok();
    Ok(Inventory {
        count: total.0 as usize,
        bytes: total.1 as u64,
        matched: matched.0 as usize,
        matched_bytes: matched.1 as u64,
        has_more: query.offset.saturating_add(entries.len()) < matched.0 as usize,
        recent: entries,
        database_bytes,
        wal_bytes,
        journal_mode,
    })
}

fn originals(path: &Path, query: &Query) -> io::Result<Inventory> {
    let mut entries = Vec::new();
    if !directory_exists(path)? {
        return Ok(Inventory::default());
    }
    for entry in fs::read_dir(path)? {
        let path = entry?.path();
        let Some(format) = archive::managed_format(&path) else {
            continue;
        };
        let meta = path.symlink_metadata()?;
        if !meta.is_file() {
            continue;
        }
        let bytes = meta.len();
        let modified = meta.modified().ok().map(DateTime::from);
        let matches = query.min_bytes.is_none_or(|min| bytes >= min)
            && query.max_bytes.is_none_or(|max| bytes <= max);
        if matches {
            entries.push(Entry {
                key: path
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default()
                    .into(),
                bytes,
                time: modified,
                format: Some(format.to_owned()),
                ..Entry::default()
            });
        }
    }
    let total_bytes = entries.iter().map(|entry| entry.bytes).sum();
    let total = entries.len();
    entries.sort_unstable_by(|a, b| {
        let order = match query.sort {
            SortField::Size => a.bytes.cmp(&b.bytes),
            _ => a.time.cmp(&b.time),
        };
        let order = if query.descending {
            order.reverse()
        } else {
            order
        };
        order.then_with(|| a.key.cmp(&b.key))
    });
    let offset = query.offset.min(entries.len());
    let limit = query.limit.clamp(1, MAX_PAGE_SIZE);
    let page = entries
        .into_iter()
        .skip(offset)
        .take(limit)
        .collect::<Vec<_>>();
    Ok(Inventory {
        count: total,
        bytes: total_bytes,
        matched: total,
        matched_bytes: total_bytes,
        has_more: offset + page.len() < total,
        recent: page,
        ..Inventory::default()
    })
}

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
    if meta.is_dir() || fs::metadata(path)?.is_dir() {
        Ok(true)
    } else {
        Err(io::ErrorKind::NotADirectory.into())
    }
}

fn uses_supported_log(path: &Path) -> io::Result<bool> {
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
