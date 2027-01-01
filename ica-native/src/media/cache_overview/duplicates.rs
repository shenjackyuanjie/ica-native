//! 仅由缓存窗口显式触发。只读扫描不留持久化指纹，确认时按组重新比对原始字节。

use super::{
    cache::{self, Key, shared},
    open_readonly,
};
use crate::model::MAX_IMAGE_BYTES;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Result, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path, time::Duration};

#[derive(Default, Debug)]
pub struct Summary {
    pub groups: usize,
    pub copies: usize,
    pub bytes: u64,
}

#[derive(Default)]
pub struct Plan {
    pub summary: Summary,
    groups: Vec<Group>,
}

struct Group {
    digest: Key,
    keys: Vec<Key>,
    size: usize,
    shared: bool,
}

impl Group {
    fn record(&self, total: &mut Summary) {
        let copies = self.keys.len() - usize::from(!self.shared);
        total.groups += 1;
        total.copies += copies;
        total.bytes += (copies * self.size) as u64;
    }
}

/// 只哈希长度重复或与已有共享内容等长的候选项。扫描结果仅包含键和摘要。
#[must_use]
pub fn scan(root: &Path) -> Option<Plan> {
    let path = root.join("cache").join(cache::DB_FILE);
    if !path.try_exists().ok()? {
        return Some(Plan::default());
    }
    let mut db = open_readonly(&path)?;
    let tx = db.transaction().ok()?;
    inspect(&tx).ok()
}

fn inspect(db: &Connection) -> Result<Plan> {
    let shared_enabled = shared::enabled(db)?;
    let existing = if shared_enabled {
        "UNION SELECT length(bytes) FROM image_shared"
    } else {
        ""
    };
    let mut stmt = db.prepare(&format!(
        "SELECT key, bytes FROM image WHERE length(bytes) BETWEEN 1 AND ?1
         AND length(bytes) IN (SELECT length(bytes) FROM image
             GROUP BY length(bytes) HAVING count(*)>1 {existing})"
    ))?;
    let mut candidates = HashMap::<Key, Group>::new();
    let mut rows = stmt.query([MAX_IMAGE_BYTES as i64])?;
    while let Some(row) = rows.next()? {
        let bytes = row
            .get_ref(1)?
            .as_blob()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        let digest = Key::from(Sha256::digest(bytes));
        candidates
            .entry(digest)
            .or_insert_with(|| Group {
                digest,
                keys: Vec::new(),
                size: bytes.len(),
                shared: false,
            })
            .keys
            .push(row.get(0)?);
    }
    if shared_enabled {
        let mut stmt = db.prepare("SELECT digest FROM image_shared")?;
        for digest in stmt.query_map([], |r| r.get::<_, Key>(0))? {
            if let Some(group) = candidates.get_mut(&digest?) {
                group.shared = true;
            }
        }
    }
    let mut plan = Plan::default();
    for group in candidates
        .into_values()
        .filter(|g| g.shared || g.keys.len() > 1)
    {
        group.record(&mut plan.summary);
        plan.groups.push(group);
    }
    Ok(plan)
}

/// 每组独立提交，避免长时间占用写锁。期间已变化的组跳过，出错保留已完成的统计。
///
/// # Errors
/// 数据库忙、不可写或事务失败时，返回已成功提交的统计，不包含失败的组。
pub fn merge(root: &Path, plan: Plan) -> Result<Summary, Summary> {
    let mut done = Summary::default();
    let result = (|| -> Result<()> {
        let path = root.join("cache").join(cache::DB_FILE);
        let _guard = open_readonly(&path).ok_or(rusqlite::Error::InvalidQuery)?;
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        shared::init(&db)?;
        for group in plan.groups {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if merge_group(&tx, &group)? {
                tx.commit()?;
                group.record(&mut done);
            }
        }
        Ok(())
    })();
    if result.is_ok() { Ok(done) } else { Err(done) }
}

fn merge_group(db: &Connection, group: &Group) -> Result<bool> {
    let digest = group.digest;
    let existing: Option<Vec<u8>> = db
        .query_row(
            "SELECT bytes FROM image_shared WHERE digest=?1 AND length(bytes)=?2",
            params![digest, group.size as i64],
            |r| r.get(0),
        )
        .optional()?;
    if existing.is_some() != group.shared {
        return Ok(false);
    }
    let data = if let Some(bytes) = existing {
        bytes
    } else {
        let Some(bytes) = db
            .query_row(
                "SELECT bytes FROM image WHERE key=?1 AND length(bytes)=?2",
                params![group.keys[0], group.size as i64],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?
        else {
            return Ok(false);
        };
        if Key::from(Sha256::digest(&bytes)) != digest {
            return Ok(false);
        }
        db.execute(
            "INSERT INTO image_shared(digest,bytes) VALUES(?1,?2)",
            params![digest, bytes],
        )?;
        bytes
    };
    for key in &group.keys {
        // BLOB 相等才允许替换，摘要碰撞、同键改写或淘汰均使整组回滚。
        if db.execute(
            "UPDATE image SET bytes=x'' WHERE key=?1 AND bytes=?2",
            params![key, data],
        )? != 1
        {
            return Ok(false);
        }
        db.execute(
            "INSERT INTO image_ref(key,digest) VALUES(?1,?2)",
            params![key, digest],
        )?;
    }
    let saved = (group.keys.len() - usize::from(!group.shared)) * group.size;
    if db.execute(
        "UPDATE image_meta SET total_bytes=total_bytes-?1 WHERE id=1 AND total_bytes>=?1",
        [saved as i64],
    )? != 1
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(true)
}
