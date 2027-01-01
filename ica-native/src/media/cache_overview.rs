//! 聊天图片缓存的只读分页查询和低成本元数据修复。

use std::{
    fs,
    io::{self, Read},
    path::Path,
    time::Duration,
};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, config::DbConfig, params};

use super::{archive, cache};

pub mod duplicates;
mod thumbnail;
pub use thumbnail::thumbnail;

pub const DEFAULT_PAGE_SIZE: usize = 50;
pub const MAX_PAGE_SIZE: usize = 4096;

/// 页面汇总和当前页。count/bytes 是整个数据库，matched_* 是筛选结果。
#[derive(Default)]
pub struct Inventory {
    pub count: usize,
    pub bytes: u64,
    pub matched: usize,
    pub matched_bytes: u64,
    pub recent: Vec<Entry>,
    pub database_bytes: u64,
    pub wal_bytes: u64,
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
    /// 已有缓存实际保存的来源（通常为域名），不补造 URL。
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
    Account,
    Room,
    Message,
    Format,
    Key,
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
    #[must_use]
    pub fn page(limit: usize) -> Self {
        Self {
            limit: limit.clamp(1, MAX_PAGE_SIZE),
            ..Self::default()
        }
    }
}

/// 库或目录尚未建立时返回空页；库损坏或无法安全读取时返回 `None`。
#[must_use]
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
    let Some(meta) = existing(&path).ok()? else {
        return Some(Inventory::default());
    };
    if !is_regular_file(&meta) {
        return None;
    }
    query_db(open_readonly(&path)?, &path, query).ok()
}

/// 只读取图片编码头，不解码像素；用于补齐旧缓存或写入时遗漏的尺寸/格式。
#[must_use]
pub fn refresh_metadata(root: Option<&Path>) -> usize {
    let Some(root) = root else {
        return 0;
    };
    let path = root.join("cache").join(cache::DB_FILE);
    if open_readonly(&path).is_none() {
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
        "SELECT i.key FROM image i LEFT JOIN image_info info ON info.key=i.key
         WHERE info.width IS NULL OR info.height IS NULL OR info.format IS NULL",
    ) else {
        return 0;
    };
    let Ok(mut rows) = statement.query([]) else {
        return 0;
    };
    let mut updates = Vec::new();
    while let Ok(Some(row)) = rows.next() {
        let Ok(key) = row.get::<_, cache::Key>(0) else {
            continue;
        };
        let Ok(Some(bytes)) =
            cache::shared::read(&db, &key, crate::model::MAX_IMAGE_BYTES as i64, i64::MIN)
        else {
            continue;
        };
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
    drop(rows);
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

fn query_db(mut db: Connection, path: &Path, query: &Query) -> rusqlite::Result<Inventory> {
    db.execute_batch("PRAGMA temp_store = MEMORY;")?;
    // 汇总和当前页共用一个读事务，避免缓存写入夹在两个查询之间。
    let db = db.transaction()?;
    let columns = db
        .prepare("SELECT name FROM pragma_table_info('image_info')")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let has_column = |name: &str| columns.iter().any(|column| column == name);
    let has_info = has_column("key");
    let join = if has_info {
        "LEFT JOIN image_info info ON info.key = i.key"
    } else {
        ""
    };
    let column = |name: &str| {
        if has_info && has_column(name) {
            format!("info.{name}")
        } else {
            "NULL".to_owned()
        }
    };
    let width = column("width");
    let height = column("height");
    let source = format!("nullif({}, '')", column("source"));
    let image_format = format!("nullif({}, '')", column("format"));
    let account = column("account");
    let room = column("room");
    let message = column("message");
    // image 是 WITHOUT ROWID 表，touched 排在大 BLOB 后。按其它字段排序或跳末页时，
    // 逐键回表会遍历图片溢出页。分开扫描长度与时间，让 SQLite 从覆盖索引取时间，
    // 只关联两份轻量元数据。旧库没有时间索引时也能执行。
    // 每行显示完整文件大小，但汇总只计算一次共享内容。先提取长度再关联，避免读取整张图片。
    let sizes = if cache::shared::enabled(&db)? {
        "direct AS MATERIALIZED (SELECT key,length(bytes) AS n FROM image),
         payload AS MATERIALIZED (SELECT digest,length(bytes) AS n FROM image_shared),
         sizes AS MATERIALIZED (SELECT d.key,coalesce(p.n,d.n) AS byte_count,p.digest FROM direct d
            LEFT JOIN image_ref r ON d.n=0 AND d.key=r.key LEFT JOIN payload p ON r.digest=p.digest)"
    } else {
        "sizes AS MATERIALIZED (SELECT key,length(bytes) AS byte_count,NULL AS digest FROM image)"
    };
    let where_clause = format!(
        "WHERE (?1 IS NULL OR i.byte_count >= ?1)
         AND (?2 IS NULL OR i.byte_count <= ?2)
         AND (?3 IS NULL OR {width} >= ?3)
         AND (?4 IS NULL OR {width} <= ?4)
         AND (?5 IS NULL OR {height} >= ?5)
         AND (?6 IS NULL OR {height} <= ?6)
         AND (?7 = ''
              OR instr(lower({source}), ?7) > 0
              OR instr(CAST({account} AS TEXT), ?7) > 0
              OR instr(CAST({room} AS TEXT), ?7) > 0
              OR instr(CAST({message} AS TEXT), ?7) > 0
              OR instr(lower(hex(i.key)), ?7) > 0)"
    );
    let source_filter = query.source.trim().to_ascii_lowercase();
    let filter_params = params![
        query
            .min_bytes
            .map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
        query
            .max_bytes
            .map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
        query.min_width.map(i64::from),
        query.max_width.map(i64::from),
        query.min_height.map(i64::from),
        query.max_height.map(i64::from),
        source_filter,
    ];
    let counts = |row: &rusqlite::Row<'_>| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?));
    let aggregate = "SELECT coalesce(sum(keys),0),coalesce(sum(byte_count),0) FROM (SELECT count(*) AS keys, max(i.byte_count) AS byte_count FROM sizes i";
    let group = "GROUP BY i.digest, CASE WHEN i.digest IS NULL THEN i.key END)";
    let total = db.query_row(&format!("WITH {sizes} {aggregate} {group}"), [], counts)?;
    let matched = db.query_row(
        &format!("WITH {sizes} {aggregate} {join} {where_clause} {group}"),
        filter_params,
        counts,
    )?;
    let sort = match query.sort {
        SortField::Recent => "usage.touched",
        SortField::Size => "i.byte_count",
        SortField::Width => &width,
        SortField::Height => &height,
        SortField::Source => &source,
        SortField::Account => &account,
        SortField::Room => &room,
        SortField::Message => &message,
        SortField::Format => &image_format,
        SortField::Key => "i.key",
    };
    let direction = if query.descending { "DESC" } else { "ASC" };
    let order = if query.sort == SortField::Key {
        format!("i.key {direction}")
    } else {
        format!("{sort} {direction} NULLS LAST, i.key {direction}")
    };
    let limit = i64::try_from(query.limit.clamp(1, MAX_PAGE_SIZE)).unwrap();
    let offset = i64::try_from(query.offset).unwrap_or(i64::MAX);
    let mut statement = db.prepare(&format!(
        "WITH {sizes}, usage AS MATERIALIZED (SELECT key, touched FROM image)
         SELECT hex(i.key), i.byte_count, usage.touched, {width}, {height},
                {account}, {room}, {message}, {source}, {image_format}
         FROM sizes i JOIN usage ON usage.key = i.key {join} {where_clause}
         ORDER BY {order} LIMIT ?8 OFFSET ?9"
    ))?;
    let entries = statement
        .query_map(
            rusqlite::params_from_iter(filter_params.iter().chain(params![limit, offset]).copied()),
            |row| {
                Ok(Entry {
                    key: row.get(0)?,
                    bytes: row.get::<_, i64>(1)? as u64,
                    time: DateTime::from_timestamp_micros(row.get(2)?),
                    width: row
                        .get::<_, Option<i64>>(3)?
                        .and_then(|v| u32::try_from(v).ok()),
                    height: row
                        .get::<_, Option<i64>>(4)?
                        .and_then(|v| u32::try_from(v).ok()),
                    account: row.get(5)?,
                    room: row.get(6)?,
                    message: row
                        .get::<_, Option<i64>>(7)?
                        .and_then(|v| u64::try_from(v).ok()),
                    source: row.get(8)?,
                    format: row.get(9)?,
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let database_bytes = fs::metadata(path).map_or_default(|meta| meta.len());
    let wal_bytes = fs::metadata(path.with_file_name(format!("{}-wal", cache::DB_FILE)))
        .map_or_default(|meta| meta.len());
    Ok(Inventory {
        count: total.0 as usize,
        bytes: total.1 as u64,
        matched: matched.0 as usize,
        matched_bytes: matched.1 as u64,
        recent: entries,
        database_bytes,
        wal_bytes,
    })
}

fn originals(path: &Path, query: &Query) -> io::Result<Inventory> {
    let mut entries = Vec::new();
    let mut inventory = Inventory::default();
    if !directory_exists(path)? {
        return Ok(inventory);
    }
    let filter = query.source.trim().to_ascii_lowercase();
    let needs_dimensions = query.min_width.is_some()
        || query.max_width.is_some()
        || query.min_height.is_some()
        || query.max_height.is_some();
    for entry in fs::read_dir(path)? {
        let path = entry?.path();
        let Some(format) = archive::managed_format(&path) else {
            continue;
        };
        let Some(meta) = existing(&path)? else {
            // 原图可能在扫描期间因缓存淘汰消失。
            continue;
        };
        if !is_regular_file(&meta) {
            continue;
        }
        let bytes = meta.len();
        inventory.count += 1;
        inventory.bytes = inventory.bytes.saturating_add(bytes);
        let key = path
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or_default();
        let matches = !needs_dimensions
            && query.min_bytes.is_none_or(|min| bytes >= min)
            && query.max_bytes.is_none_or(|max| bytes <= max)
            && (filter.is_empty() || key.to_ascii_lowercase().contains(&filter));
        if matches {
            inventory.matched_bytes = inventory.matched_bytes.saturating_add(bytes);
            entries.push(Entry {
                key: key.to_owned(),
                bytes,
                time: meta.modified().ok().map(DateTime::from),
                format: Some(format.to_owned()),
                ..Entry::default()
            });
        }
    }
    inventory.matched = entries.len();
    entries.sort_unstable_by(|a, b| {
        let (a, b) = if query.descending { (b, a) } else { (a, b) };
        let order = match query.sort {
            SortField::Size => a.bytes.cmp(&b.bytes),
            SortField::Format => a.format.cmp(&b.format),
            SortField::Key => a.key.cmp(&b.key),
            _ => a.time.cmp(&b.time),
        };
        order
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| a.format.cmp(&b.format))
    });
    let offset = query.offset.min(entries.len());
    let limit = query.limit.clamp(1, MAX_PAGE_SIZE);
    inventory.recent = entries.into_iter().skip(offset).take(limit).collect();
    Ok(inventory)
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

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn is_regular_file(meta: &fs::Metadata) -> bool {
    meta.is_file() && !is_link(meta)
}

fn open_regular(path: &Path) -> Option<fs::File> {
    if !is_regular_file(&path.symlink_metadata().ok()?) {
        return None;
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    is_regular_file(&file.metadata().ok()?).then_some(file)
}

fn open_readonly(path: &Path) -> Option<Connection> {
    let mut header = [0; 20];
    open_regular(path)?.read_exact(&mut header).ok()?;
    if !header.starts_with(b"SQLite format 3\0") {
        return None;
    }
    let sidecar = |ext| existing(&path.with_file_name(format!("{}-{ext}", cache::DB_FILE)));
    let wal = sidecar("wal").ok()?;
    let shm = sidecar("shm").ok()?;
    if sidecar("journal")
        .ok()?
        .as_ref()
        .is_some_and(|meta| !is_regular_file(meta))
    {
        return None;
    }
    // WAL 模式下两个边车都必须已存在；不要为了概览或缩略图创建它们。
    match &header[18..] {
        [1, 1] if wal.is_none() && shm.is_none() => {}
        [2, 2]
            if wal.as_ref().is_some_and(is_regular_file)
                && shm.as_ref().is_some_and(is_regular_file) => {}
        _ => return None,
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = Connection::open_with_flags(path, flags).ok()?;
    db.busy_timeout(Duration::from_millis(250)).ok()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .ok()?;
    if wal.is_some() {
        db.query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'image_meta'",
            [],
            |_| Ok(()),
        )
        .ok()?;
    }
    Some(db)
}
