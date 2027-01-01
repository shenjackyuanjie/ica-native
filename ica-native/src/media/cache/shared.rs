//! 普通图片仍写在 image 内。只有用户确认合并后，空 BLOB 才表示通过 image_ref 取共享内容。
//! 每个键仍有独立的使用时间和来源；删除最后一个引用才释放实际字节。

use super::Key;
use rusqlite::{Connection, OptionalExtension, Result, params};

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS image_shared (
        digest BLOB PRIMARY KEY, bytes BLOB NOT NULL
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS image_ref (
        key BLOB PRIMARY KEY, digest BLOB NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS image_ref_digest ON image_ref(digest);",
    )
}

pub fn enabled(db: &Connection) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='image_ref')",
        [],
        |r| r.get(0),
    )
}

/// 缩略图、元数据修复和普通聊天共用读取路径；仅聊天命中后另行更新 touched。
pub fn read(db: &Connection, key: &Key, limit: i64, cutoff: i64) -> Result<Option<Vec<u8>>> {
    let bytes: Option<Vec<u8>> = db
        .query_row(
            "SELECT bytes FROM image WHERE key=?1 AND length(bytes)<=?2 AND touched>=?3",
            params![key, limit, cutoff],
            |row| row.get(0),
        )
        .optional()?;
    if !bytes.as_ref().is_some_and(Vec::is_empty) {
        return Ok(bytes);
    }
    db.query_row(
        "SELECT s.bytes FROM image_ref r JOIN image_shared s USING(digest)
         JOIN image i ON i.key=r.key WHERE r.key=?1 AND length(s.bytes) BETWEEN 1 AND ?2
         AND i.touched>=?3 AND length(i.bytes)=0",
        params![key, limit, cutoff],
        |row| row.get(0),
    )
    .optional()
}

/// 调用方已持有写事务。返回本次真正释放的字节，仍被其他键引用时为零。
pub fn unlink(db: &Connection, key: &Key) -> Result<i64> {
    let digest: Option<Key> = db
        .query_row(
            "DELETE FROM image_ref WHERE key=?1 RETURNING digest",
            [key],
            |r| r.get(0),
        )
        .optional()?;
    let Some(digest) = digest else {
        return Ok(0);
    };
    Ok(db
        .query_row(
            "DELETE FROM image_shared WHERE digest=?1
        AND NOT EXISTS (SELECT 1 FROM image_ref WHERE digest=?1) RETURNING length(bytes)",
            [digest],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}
