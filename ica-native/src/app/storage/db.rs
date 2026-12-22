//! SQLite 表结构与行读写。表形与 Electron `SQLStorageProvider` 的最终版本（dbVersion 27）一致：
//! CPUI 同步出的库是标准 Icalingua 历史库，CPUI 也能只读打开 Electron 写出的库。

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use rusqlite::types::Value as DbValue;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params, params_from_iter};
use serde_json::{Map, Value, json};

use crate::bridge::patch::MessagePatch;

/// 与 Electron 的 `dbVersionLatest` 对齐。
pub const SCHEMA_VERSION: i64 = 27;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS dbVersion (dbVersion INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS rooms (
  roomId TEXT PRIMARY KEY NOT NULL, roomName TEXT, \"index\" INTEGER, unreadCount INTEGER,
  priority INTEGER, notifyMode INTEGER, utime INTEGER, users TEXT, lastMessage TEXT,
  at TEXT, atMessageId TEXT, autoDownload INTEGER, downloadPath TEXT
);
CREATE TABLE IF NOT EXISTS messages (
  _id TEXT PRIMARY KEY NOT NULL, senderId TEXT, username TEXT, content TEXT, code TEXT,
  timestamp TEXT, date TEXT, role TEXT, file TEXT, files TEXT, time INTEGER,
  replyMessage TEXT, at TEXT, deleted INTEGER, system INTEGER, mirai TEXT, reveal INTEGER,
  flash INTEGER, title TEXT, roomId INTEGER, anonymousId TEXT, anonymousflag TEXT, hide INTEGER,
  bubble_id INTEGER, subid INTEGER, recallInfo TEXT, markdown INTEGER, button_rows TEXT,
  emoji_reactions TEXT
);
CREATE TABLE IF NOT EXISTS ignoredChats (id INTEGER PRIMARY KEY NOT NULL, name TEXT);
CREATE TABLE IF NOT EXISTS chatGroups (
  name TEXT PRIMARY KEY NOT NULL, \"index\" INTEGER, rooms TEXT, includeAllPersonal INTEGER DEFAULT 0
);
CREATE TABLE IF NOT EXISTS dbMetadata (name TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
";

const REDACTIONS: &str = "CREATE TABLE IF NOT EXISTS cpuiRedactions (_id TEXT NOT NULL, scope INTEGER NOT NULL DEFAULT 0, deleted INTEGER, hide INTEGER, reveal INTEGER, flash INTEGER, recallInfo TEXT, PRIMARY KEY(_id,scope));";
const REMOVED: &str = "CREATE TABLE IF NOT EXISTS cpuiRemoved (_id TEXT NOT NULL,scope INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(_id,scope));";

/// 旧 CPUI 墓碑是账号级的；表结构在当前事务内切换，0 保留其原作用域。
fn create_markers(conn: &Connection) -> Result<(), String> {
    for (table, schema, columns) in [
        (
            "cpuiRedactions",
            REDACTIONS,
            "_id,deleted,hide,reveal,flash,recallInfo",
        ),
        ("cpuiRemoved", REMOVED, "_id"),
    ] {
        conn.execute_batch(schema).map_err(db_err)?;
        let existing = column_names(conn, table)?;
        if table == "cpuiRedactions" && !existing.contains("recallInfo") {
            conn.execute("ALTER TABLE cpuiRedactions ADD COLUMN recallInfo TEXT", [])
                .map_err(db_err)?;
        }
        if !existing.contains("scope") {
            let migration = format!(
                "ALTER TABLE {table} RENAME TO {table}Legacy; {schema}
                INSERT INTO {table} ({columns}) SELECT {columns} FROM {table}Legacy;
                DROP TABLE {table}Legacy;"
            );
            conn.execute_batch(&migration).map_err(db_err)?;
        }
    }
    Ok(())
}

/// 消息表的列顺序；读旧库时缺的列补 NULL。
const MESSAGE_COLUMNS: [&str; 29] = [
    "_id",
    "senderId",
    "username",
    "content",
    "code",
    "timestamp",
    "date",
    "role",
    "file",
    "files",
    "time",
    "replyMessage",
    "at",
    "deleted",
    "system",
    "mirai",
    "reveal",
    "flash",
    "title",
    "roomId",
    "anonymousId",
    "anonymousflag",
    "hide",
    "bubble_id",
    "subid",
    "recallInfo",
    "markdown",
    "button_rows",
    "emoji_reactions",
];

fn db_err(error: rusqlite::Error) -> String {
    format!("本地历史库错误：{error}")
}

fn io_err(error: std::io::Error) -> String {
    format!("本地历史库目录不可写：{error}")
}

/// 以读写并可按需创建的方式打开同步库：补齐父目录，设置 2 秒忙等待，再确保表形兼容。
///
/// 仅用于已确认身份的本账号镜像库；写入失败由调用方转成状态提示。
/// 以只读方式浏览已有库应使用 [`open_reader`]。
pub fn open_writer(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io_err)?;
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )
    .map_err(db_err)?;
    conn.busy_timeout(Duration::from_millis(2_000))
        .map_err(db_err)?;
    create_schema(&conn)?;
    Ok(conn)
}

/// 离线只读打开：不建文件、不建表，任何写入都会被 SQLite 拒绝。
pub fn open_reader(path: &Path) -> Result<Connection, String> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(db_err)
}

/// 在单个事务里建立或补齐同步库表形。
///
/// 已带 `dbVersion` 的库只接受 [`SCHEMA_VERSION`]，其它版本直接报错、不擅自升级；
/// 同版本或原版旧库只补缺失列与索引，不覆盖已有行，也不改写原版记录的版本号。
/// 早期的 CPUI 墓碑表会在此切换到按会话作用域的布局。
pub fn create_schema(conn: &Connection) -> Result<(), String> {
    let transaction = conn.unchecked_transaction().map_err(db_err)?;
    if table_exists(conn, "dbVersion")?
        && let Some(version) = conn
            .query_row("SELECT dbVersion FROM dbVersion LIMIT 1", [], |row| {
                row.get::<_, i64>(0)
            })
            .optional()
            .map_err(db_err)?
        && version != SCHEMA_VERSION
    {
        return Err(format!(
            "历史库版本 v{version}，请先用匹配的原版客户端升级或更换镜像目录（当前支持 v{SCHEMA_VERSION}）"
        ));
    }
    conn.execute_batch(SCHEMA).map_err(db_err)?;
    // 只补齐旧库缺少的列，保留 Electron 的原版升级版本号和已有数据。
    for (table, columns) in [("rooms", ROOM_COLUMNS), ("chatGroups", GROUP_COLUMNS)] {
        let existing = column_names(conn, table)?;
        for &(name, ty) in &columns[1..] {
            if !existing.contains(name) {
                conn.execute(
                    &format!("ALTER TABLE {table} ADD COLUMN \"{name}\" {ty}"),
                    [],
                )
                .map_err(db_err)?;
            }
        }
    }
    let existing = column_names(conn, "messages")?;
    for &name in &MESSAGE_COLUMNS[1..] {
        if existing.contains(name) {
            continue;
        }
        let ty = match name {
            "time" | "deleted" | "system" | "reveal" | "flash" | "roomId" | "hide"
            | "bubble_id" | "subid" | "markdown" => "INTEGER",
            _ => "TEXT",
        };
        conn.execute(
            &format!(r#"ALTER TABLE messages ADD COLUMN "{name}" {ty}"#),
            [],
        )
        .map_err(db_err)?;
    }
    conn.execute_batch("
CREATE INDEX IF NOT EXISTS rooms_unreadCount_priority_utime_index ON rooms (unreadCount, priority, utime);
CREATE INDEX IF NOT EXISTS messages_roomId_time_index ON messages (roomId, time);
CREATE INDEX IF NOT EXISTS messages_senderId_roomId_time_index ON messages (senderId, roomId, time);
    ").map_err(db_err)?;
    create_markers(conn)?;
    conn.execute(
        "INSERT INTO dbVersion (dbVersion) SELECT ?1 WHERE NOT EXISTS (SELECT 1 FROM dbVersion)",
        params![SCHEMA_VERSION],
    )
    .map_err(db_err)?;
    transaction.commit().map_err(db_err)
}

pub fn table_exists(conn: &Connection, name: &str) -> Result<bool, String> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![name],
            |row| row.get(0),
        )
        .map_err(db_err)?;
    Ok(count > 0)
}

const ROOM_COLUMNS: &[(&str, &str)] = &[
    ("roomId", "TEXT"),
    ("roomName", "TEXT"),
    ("index", "INTEGER"),
    ("unreadCount", "INTEGER"),
    ("priority", "INTEGER"),
    ("notifyMode", "INTEGER"),
    ("utime", "INTEGER"),
    ("lastMessage", "TEXT"),
    ("at", "TEXT"),
    ("autoDownload", "INTEGER"),
    ("downloadPath", "TEXT"),
    ("users", "TEXT"),
    ("atMessageId", "TEXT"),
];
const GROUP_COLUMNS: &[(&str, &str)] = &[
    ("name", "TEXT"),
    ("index", "INTEGER"),
    ("rooms", "TEXT"),
    ("includeAllPersonal", "INTEGER DEFAULT 0"),
];

fn select_columns(
    conn: &Connection,
    table: &str,
    columns: &[(&str, &str)],
) -> Result<String, String> {
    let existing = column_names(conn, table)?;
    Ok(columns
        .iter()
        .map(|&(name, _)| {
            if existing.contains(name) {
                format!(r#""{name}""#)
            } else {
                format!(r#"NULL AS "{name}""#)
            }
        })
        .collect::<Vec<_>>()
        .join(","))
}

/// 一份会话行，字段与 Electron `rooms` 表一一对应。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomRow {
    pub room_id: String,
    pub name: String,
    pub index: i64,
    pub users: Option<String>,
    pub at_message_id: Option<String>,
    /// 区分旧桥省略字段和明确传 null 的已读操作。
    pub at_id_supplied: bool,
    pub unread: i64,
    pub priority: i64,
    pub notify_mode: Option<i64>,
    pub utime: i64,
    pub last_message: Option<String>,
    pub at: Option<String>,
    pub auto_download: Option<bool>,
    pub download_path: Option<String>,
}

/// 一份聊天分组行。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupRow {
    pub name: String,
    pub index: i64,
    pub rooms: String,
    pub include_all_personal: bool,
}

const ROOM_UPSERT: &str = "
INSERT INTO rooms (roomId, roomName, \"index\", unreadCount, priority, notifyMode, utime, users, lastMessage, at, atMessageId, autoDownload, downloadPath)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
ON CONFLICT(roomId) DO UPDATE SET roomName = excluded.roomName, \"index\" = excluded.\"index\",
  unreadCount = excluded.unreadCount, priority = excluded.priority, notifyMode = COALESCE(excluded.notifyMode,rooms.notifyMode),
  utime = excluded.utime, users = COALESCE(excluded.users, rooms.users), lastMessage = excluded.lastMessage, at = excluded.at,
  atMessageId = CASE WHEN ?14 THEN excluded.atMessageId ELSE rooms.atMessageId END,
  autoDownload = COALESCE(excluded.autoDownload,rooms.autoDownload), downloadPath = COALESCE(excluded.downloadPath,rooms.downloadPath)
WHERE (roomName, \"index\", unreadCount, priority, utime, lastMessage, at) IS NOT (?2,?3,?4,?5,?7,?9,?10)
   OR (?6 IS NOT NULL AND notifyMode IS NOT ?6) OR (?8 IS NOT NULL AND users IS NOT ?8)
   OR (?14 AND atMessageId IS NOT ?11) OR (?12 IS NOT NULL AND autoDownload IS NOT ?12)
   OR (?13 IS NOT NULL AND downloadPath IS NOT ?13)
";

/// 插入或更新一份房间快照；对已有行，值未变化时不会执行更新。
///
/// `notify_mode`、`users`、`auto_download`、`download_path` 为 `None` 时保留旧值，
/// 避免缺少字段的原始帧抹掉已同步设置；`at_message_id` 则只在 `at_id_supplied` 为真时覆盖，
/// 以便显式已读能清空它，而旧桥省略字段时仍保留旧值。
pub fn upsert_room(conn: &Connection, row: &RoomRow) -> Result<(), String> {
    conn.prepare_cached(ROOM_UPSERT)
        .map_err(db_err)?
        .execute(params![
            row.room_id,
            row.name,
            row.index,
            row.unread,
            row.priority,
            row.notify_mode,
            row.utime,
            row.users,
            row.last_message,
            row.at,
            row.at_message_id,
            row.auto_download.map(i64::from),
            row.download_path,
            row.at_id_supplied,
        ])
        .map_err(db_err)?;
    Ok(())
}

const GROUP_UPSERT: &str = "
INSERT INTO chatGroups (name, \"index\", rooms, includeAllPersonal) VALUES (?1, ?2, ?3, ?4)
ON CONFLICT(name) DO UPDATE SET \"index\" = excluded.\"index\", rooms = excluded.rooms,
  includeAllPersonal = excluded.includeAllPersonal
WHERE (\"index\",rooms,includeAllPersonal) IS NOT (?2,?3,?4)
";

/// 按分组名插入或更新一行；`rooms` 保持调用方给出的 JSON 文本，只在内容变化时写回。
pub fn upsert_group(conn: &Connection, row: &GroupRow) -> Result<(), String> {
    conn.prepare_cached(GROUP_UPSERT)
        .map_err(db_err)?
        .execute(params![
            row.name,
            row.index,
            row.rooms,
            i64::from(row.include_all_personal)
        ])
        .map_err(db_err)?;
    Ok(())
}

/// 原版房间快照为合并（不能因从会话列表移除就丢掉离线历史）；分组只在有效权威快照到达时校准。
pub fn write_changes(
    conn: &Connection,
    rooms: &[RoomRow],
    groups: Option<&[GroupRow]>,
) -> Result<(), String> {
    conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
    let outcome = (|| {
        for room in rooms {
            upsert_room(conn, room)?;
        }
        if let Some(groups) = groups {
            let mut old = conn
                .prepare("SELECT name FROM chatGroups")
                .map_err(db_err)?;
            let mut removed = old
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(db_err)?
                .collect::<Result<HashSet<_>, _>>()
                .map_err(db_err)?;
            for group in groups {
                removed.remove(&group.name);
                upsert_group(conn, group)?;
            }
            for name in removed {
                conn.execute("DELETE FROM chatGroups WHERE name = ?1", [name])
                    .map_err(db_err)?;
            }
        }
        Ok(())
    })();
    finish_transaction(conn, outcome)
}

/// 统一事务收尾：写失败与提交失败都回滚，连接不会停在未结束的事务里。
pub fn finish_transaction(conn: &Connection, outcome: Result<(), String>) -> Result<(), String> {
    match outcome {
        Ok(()) => match conn.execute_batch("COMMIT") {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(db_err(error))
            }
        },
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// 读取全部房间，按最近活跃时间倒序、同时间按房间 ID 升序排列。
///
/// 兼容缺少后加列的原版库（缺失列读成空值），并把行视为已显式提供 `atMessageId`。
pub fn load_rooms(conn: &Connection) -> Result<Vec<RoomRow>, String> {
    let fields = select_columns(conn, "rooms", ROOM_COLUMNS)?;
    let mut stmt = conn
        .prepare(&format!(
            "SELECT * FROM (SELECT {fields} FROM rooms) ORDER BY COALESCE(utime,0) DESC, roomId ASC"
        ))
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |row| {
            Ok(RoomRow {
                room_id: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                name: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                index: row.get::<_, Option<i64>>(2)?.unwrap_or(0),
                unread: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
                priority: row.get::<_, Option<i64>>(4)?.unwrap_or(3),
                notify_mode: row.get::<_, Option<i64>>(5)?,
                utime: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
                last_message: row.get::<_, Option<String>>(7)?,
                at: row.get::<_, Option<String>>(8)?,
                auto_download: row.get::<_, Option<i64>>(9)?.map(|v| v != 0),
                download_path: row.get::<_, Option<String>>(10)?,
                users: row.get(11)?,
                at_message_id: row.get(12)?,
                at_id_supplied: true,
            })
        })
        .map_err(db_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
}

/// 按协议序号读取分组；原版库没有 `chatGroups` 表时返回空列表，缺失列使用默认值。
pub fn load_groups(conn: &Connection) -> Result<Vec<GroupRow>, String> {
    if !table_exists(conn, "chatGroups")? {
        return Ok(Vec::new());
    }
    let fields = select_columns(conn, "chatGroups", GROUP_COLUMNS)?;
    let mut stmt = conn
        .prepare(&format!(
            r#"SELECT * FROM (SELECT {fields} FROM chatGroups) ORDER BY COALESCE("index",0) ASC"#
        ))
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |row| {
            Ok(GroupRow {
                name: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                index: row.get::<_, Option<i64>>(1)?.unwrap_or(0),
                rooms: row
                    .get::<_, Option<String>>(2)?
                    .unwrap_or_else(|| "[]".into()),
                include_all_personal: row.get::<_, Option<i64>>(3)?.is_some_and(|v| v != 0),
            })
        })
        .map_err(db_err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(db_err)
}

fn text_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn string_of(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_owned)
}

fn recall_text_of(v: Option<&Value>) -> Option<String> {
    let value = v?;
    match value {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Object(_) => Some(value.to_string()),
        _ => None,
    }
}

fn int_of(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn bool_int(v: Option<&Value>) -> Option<i64> {
    v.and_then(crate::ica::types::message::protocol_bool)
        .map(i64::from)
}

fn json_of(v: Option<&Value>) -> Option<String> {
    v.filter(|value| !value.is_null()).map(Value::to_string)
}

fn code_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

const MESSAGE_UPSERT: &str = "
INSERT INTO messages (_id, senderId, username, content, code, timestamp, date, role, file, files, time,
  replyMessage, at, deleted, system, mirai, reveal, flash, title, roomId, anonymousId, anonymousflag,
  hide, bubble_id, subid, recallInfo, markdown, button_rows, emoji_reactions)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20,
  ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29)
ON CONFLICT(_id) DO UPDATE SET senderId = excluded.senderId, username = excluded.username,
  content = excluded.content, code = excluded.code, timestamp = excluded.timestamp,
  date = excluded.date, role = excluded.role, file = excluded.file, files = excluded.files,
  time = excluded.time, replyMessage = excluded.replyMessage, at = excluded.at,
  deleted=excluded.deleted,system=excluded.system,mirai=excluded.mirai,flash=excluded.flash,hide=excluded.hide,reveal=excluded.reveal,
  title = excluded.title, roomId = excluded.roomId,
  anonymousId = excluded.anonymousId, anonymousflag = excluded.anonymousflag,
  bubble_id = excluded.bubble_id, subid = excluded.subid, recallInfo = COALESCE(excluded.recallInfo, messages.recallInfo),
  markdown = excluded.markdown, button_rows = excluded.button_rows,
  emoji_reactions = excluded.emoji_reactions
WHERE messages.roomId IS NULL OR messages.roomId=excluded.roomId
";

/// 把一条 Bridge 报文里的消息写进库；`room_id` 来自事件外层，避免消息体缺 roomId 时归错会话。
///
/// 命中本房间或账号级删除墓碑的 ID 不再写入，迟到的历史页因此不能复活已删除消息。
/// 写入前把报文中的显隐标记与已保存的标记、撤回原因合并；报文缺 `recallInfo` 时保留旧值。
/// `_id` 冲突只允许更新同一房间（或尚未归属房间）的行，防止跨会话覆盖。
pub fn upsert_message(conn: &Connection, room_id: i64, msg: &Value) -> Result<(), String> {
    let id = text_of(msg.get("_id")).ok_or_else(|| "消息缺少 _id".to_owned())?;
    let removed: bool = conn
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM cpuiRemoved WHERE _id=?1 AND scope IN (0,?2))")
        .map_err(db_err)?
        .query_row(params![id, room_id], |row| row.get(0))
        .map_err(db_err)?;
    if removed {
        return Ok(());
    }
    let mut state = stored_visibility(conn, room_id, &id)?;
    let flag = |key: &str| {
        msg.get(key)
            .and_then(crate::ica::types::message::protocol_bool)
    };
    state.flags.merge(
        Flags {
            deleted: flag("deleted") == Some(true),
            hide: flag("hide") == Some(true),
            flash: flag("flash") == Some(true),
            ..Flags::default()
        },
        flag("reveal"),
    );
    let recall =
        recall_text_of(msg.get("recallInfo").or_else(|| msg.get("recall_info"))).or(state.recall);
    conn.execute(
        MESSAGE_UPSERT,
        params![
            &id,
            text_of(msg.get("senderId")),
            string_of(msg.get("username")),
            string_of(msg.get("content")),
            code_of(msg.get("code")),
            string_of(msg.get("timestamp")),
            string_of(msg.get("date")),
            string_of(msg.get("role")),
            json_of(msg.get("file")),
            json_of(msg.get("files")),
            int_of(msg.get("time")),
            json_of(msg.get("replyMessage")),
            json_of(msg.get("at")),
            state.flags.deleted,
            bool_int(msg.get("system")),
            json_of(msg.get("mirai")),
            state.flags.reveal,
            state.flags.flash,
            string_of(msg.get("title")),
            room_id,
            text_of(msg.get("anonymousId")),
            string_of(msg.get("anonymousflag")),
            state.flags.hide,
            int_of(msg.get("bubble_id")),
            int_of(msg.get("subid")),
            recall,
            bool_int(msg.get("markdown")),
            json_of(msg.get("button_rows")),
            json_of(msg.get("emoji_reactions")),
        ],
    )
    .map_err(db_err)?;
    Ok(())
}

/// `renewMessage` 携带的是 `Partial<Message>` 补丁；只覆盖补丁里确实出现的列。
fn patch_message(conn: &Connection, id: &str, fields: &Map<String, Value>) -> Result<(), String> {
    let mut sets: Vec<String> = Vec::new();
    let mut values: Vec<DbValue> = Vec::new();
    let mut put = |column: &str, value: Option<DbValue>| {
        sets.push(format!("{column} = ?{}", values.len() + 1));
        values.push(value.unwrap_or(DbValue::Null));
    };
    let text = |key: &str| {
        fields
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .map(DbValue::Text)
    };
    let scalar = |key: &str| text_of(fields.get(key)).map(DbValue::Text);
    let int = |key: &str| {
        fields
            .get(key)
            .and_then(Value::as_i64)
            .map(DbValue::Integer)
    };
    let flag = |key: &str| {
        fields
            .get(key)
            .and_then(crate::ica::types::message::protocol_bool)
            .map(|b| DbValue::Integer(i64::from(b)))
    };
    let raw = |key: &str| json_of(fields.get(key)).map(DbValue::Text);
    if fields.contains_key("senderId") {
        put("senderId", scalar("senderId"));
    }
    for key in ["username", "content", "timestamp", "date", "role", "title"] {
        if fields.contains_key(key) {
            put(key, text(key));
        }
    }
    if fields.contains_key("files") || fields.contains_key("file") {
        // 两列表示同一组附件，替换时不能让旧的单附件在离线解码时复活。
        put("files", raw("files"));
        put("file", raw("file"));
    }
    if fields.contains_key("replyMessage") {
        put("replyMessage", raw("replyMessage"));
    }
    if fields.contains_key("at") {
        put("at", raw("at"));
    }
    if fields.contains_key("code") {
        put("code", code_of(fields.get("code")).map(DbValue::Text));
    }
    if fields.contains_key("mirai") {
        put("mirai", raw("mirai"));
    }
    if fields.contains_key("anonymousId") {
        put("anonymousId", scalar("anonymousId"));
    }
    if fields.contains_key("anonymousflag") {
        put("anonymousflag", text("anonymousflag"));
    }
    for key in ["bubble_id", "subid", "time"] {
        if fields.contains_key(key) {
            put(key, int(key));
        }
    }
    for (key, column) in [("markdown", "markdown"), ("system", "system")] {
        if fields.contains_key(key) {
            put(column, flag(key));
        }
    }
    for (key, column) in [
        ("button_rows", "button_rows"),
        ("emoji_reactions", "emoji_reactions"),
    ] {
        if fields.contains_key(key) {
            put(column, raw(key));
        }
    }
    if sets.is_empty() {
        return Ok(());
    }
    values.push(DbValue::Text(id.to_owned()));
    let sql = format!(
        "UPDATE messages SET {} WHERE _id = ?{}",
        sets.join(", "),
        values.len()
    );
    conn.execute(&sql, params_from_iter(values.iter()))
        .map_err(db_err)?;
    Ok(())
}

/// 统一落地一条已解析的 renewMessage 补丁：遮蔽更新走共同墓碑规则；普通补丁保留旧列并覆盖涉及列。
pub fn apply_message_patch(
    conn: &Connection,
    room_id: Option<i64>,
    id: &str,
    patch: &MessagePatch,
) -> Result<(), String> {
    // 已有正文才更新原行；没有正文的局部显隐补丁保留到首次落库。
    let Some(room) = room_id.filter(|room| *room != 0) else {
        return Ok(());
    };
    let tx = conn.unchecked_transaction().map_err(db_err)?;
    let owner: Option<i64> = conn
        .query_row("SELECT roomId FROM messages WHERE _id=?1", [id], |row| {
            row.get(0)
        })
        .optional()
        .map_err(db_err)?;
    if owner.is_some_and(|existing| existing != room) {
        return Ok(());
    }
    if owner.is_some() {
        patch_message(conn, id, &patch.fields)?;
    } else if patch.contains("_id") && patch.content.is_some() && patch.contains("username") {
        let mut message = Value::Object(patch.fields.clone());
        message["_id"] = Value::String(id.to_owned());
        upsert_message(conn, room, &message)?;
    }
    let reveal = patch
        .reveal
        .or_else(|| patch.redaction_reason().map(|_| false));
    if reveal.is_some() || patch.recall_info.is_some() {
        merge_marker(
            conn,
            room,
            id,
            patch.visibility(),
            reveal,
            patch.recall_text(),
        )?;
    }
    tx.commit().map_err(db_err)
}

#[derive(Default)]
struct StoredVisibility {
    flags: Flags,
    recall: Option<String>,
}

/// 正文是已合并的最终投影。尚无正文时优先取本房间墓碑，再回退账号级。
fn stored_visibility(conn: &Connection, room: i64, id: &str) -> Result<StoredVisibility, String> {
    let sql = "SELECT deleted,hide,reveal,flash,recallInfo FROM messages WHERE _id=?1 AND roomId=?2
        UNION ALL SELECT deleted,hide,reveal,flash,recallInfo FROM cpuiRedactions WHERE _id=?1 AND scope=?2
        UNION ALL SELECT deleted,hide,reveal,flash,recallInfo FROM cpuiRedactions WHERE _id=?1 AND scope=0 LIMIT 1";
    Ok(conn
        .prepare_cached(sql)
        .map_err(db_err)?
        .query_row(params![id, room], |row| {
            Ok(StoredVisibility {
                flags: read_flags(row)?,
                recall: row.get(4)?,
            })
        })
        .optional()
        .map_err(db_err)?
        .unwrap_or_default())
}

fn merge_marker(
    conn: &Connection,
    room: i64,
    id: &str,
    flags: Flags,
    reveal: Option<bool>,
    recall: Option<String>,
) -> Result<(), String> {
    let mut state = stored_visibility(conn, room, id)?;
    state.flags.merge(flags, reveal);
    let f = state.flags;
    let recall = recall.or(state.recall);
    let update = "UPDATE messages SET deleted=?3, hide=?4, reveal=?5,flash=?6,recallInfo=?7 WHERE _id=?1 AND roomId=?2";
    let values = params![id, room, f.deleted, f.hide, f.reveal, f.flash, recall];
    if conn.execute(update, values).map_err(db_err)? == 0 {
        let insert = "INSERT INTO cpuiRedactions(_id,scope,deleted,hide,reveal,flash,recallInfo)
            VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(_id,scope) DO UPDATE SET
            deleted=excluded.deleted,hide=excluded.hide,reveal=excluded.reveal,
            flash=excluded.flash,recallInfo=excluded.recallInfo";
        conn.execute(insert, values).map_err(db_err)?;
    }
    Ok(())
}

/// 合并一条删除、隐藏或恢复标记；无正文可改时把标记暂存到作用域墓碑，待消息首次落库时再生效。
///
/// `scope` 为 `Some(room)` 时只作用于该房间；为 `None` 时写入消息或墓碑已出现过的每个作用域，
/// 并始终包含账号级作用域 0，供无法确定房间的旧广播使用。重复投递幂等。
pub fn mark_message(
    conn: &Connection,
    scope: Option<i64>,
    id: &str,
    change: MessageMark,
) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(db_err)?;
    let flags = Flags {
        deleted: change == MessageMark::Deleted,
        hide: change == MessageMark::Hidden,
        ..Flags::default()
    };
    let reveal = Some(change == MessageMark::Revealed);
    if let Some(room) = scope {
        merge_marker(conn, room, id, flags, reveal, None)?;
    } else {
        let sql = "SELECT roomId FROM messages WHERE _id=?1 AND roomId IS NOT NULL UNION SELECT scope FROM cpuiRedactions WHERE _id=?1 UNION SELECT 0";
        let mut stmt = conn.prepare(sql).map_err(db_err)?;
        let rooms = stmt
            .query_map([id], |row| row.get::<_, i64>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        for room in rooms {
            merge_marker(conn, room, id, flags, reveal, None)?;
        }
    }
    tx.commit().map_err(db_err)
}

pub type Flags = crate::model::Visibility;

fn read_flags(row: &rusqlite::Row<'_>) -> rusqlite::Result<Flags> {
    let yes = |i: usize| row.get::<_, Option<bool>>(i).map(Option::unwrap_or_default);
    Ok(Flags {
        deleted: yes(0)?,
        hide: yes(1)?,
        reveal: yes(2)?,
        flash: yes(3)?,
    })
}

/// 读取引用目标；只读模式兼容没有作用域列的旧 CPUI 库、无扩展表的原版库。
pub fn message_flags(conn: &Connection, room: i64, id: &str) -> Result<Option<Flags>, String> {
    if table_exists(conn, "cpuiRemoved")? {
        let scope = if column_names(conn, "cpuiRemoved")?.contains("scope") {
            "scope"
        } else {
            "0"
        };
        let sql =
            format!("SELECT EXISTS(SELECT 1 FROM cpuiRemoved WHERE _id=?1 AND {scope} IN (0,?2))");
        if conn
            .query_row(&sql, params![id, room], |row| row.get::<_, bool>(0))
            .map_err(db_err)?
        {
            return Ok(Some(Flags {
                deleted: true,
                ..Flags::default()
            }));
        }
    }
    let projection = select_columns(
        conn,
        "messages",
        &[("deleted", ""), ("hide", ""), ("reveal", ""), ("flash", "")],
    )?;
    let sql = format!("SELECT {projection} FROM messages WHERE _id=?1 AND roomId=?2");
    let flags = conn
        .query_row(&sql, params![id, room], read_flags)
        .optional()
        .map_err(db_err)?;
    if flags.is_some() || !table_exists(conn, "cpuiRedactions")? {
        return Ok(flags);
    }
    let scope = if column_names(conn, "cpuiRedactions")?.contains("scope") {
        "scope"
    } else {
        "0"
    };
    let sql = format!(
        "SELECT deleted,hide,reveal,flash FROM cpuiRedactions WHERE _id=?1 AND {scope} IN (0,?2) ORDER BY {scope}=0 LIMIT 1"
    );
    conn.query_row(&sql, params![id, room], read_flags)
        .optional()
        .map_err(db_err)
}

/// 显隐变更标记：删除与隐藏会把对应标记置位，恢复只置 `reveal`，不会清除已置位的删除/隐藏位。
/// 这里的软标记不等于物理删除墓碑 `cpuiRemoved`；恢复能否重新显示仍由可见性合成规则决定。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MessageMark {
    Deleted,
    Hidden,
    Revealed,
}

/// 按可选的协议房间范围删除：广播带 roomId 时只删除该房间的消息；同 ID 不属于该房间时跳过。
/// 消息尚未入库仍然留下墓碑，避免迟到的旧历史页把已删除记录写回来。
pub fn remove_messages_in_room(
    conn: &Connection,
    room_id: Option<i64>,
    ids: &[String],
) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    conn.execute_batch("BEGIN IMMEDIATE").map_err(db_err)?;
    let outcome = (|| -> Result<(), String> {
        for id in ids {
            if let Some(room) = room_id {
                let existing: Option<DbValue> = conn
                    .query_row(
                        "SELECT roomId FROM messages WHERE _id = ?1",
                        params![id],
                        |row| row.get::<_, Option<DbValue>>(0),
                    )
                    .optional()
                    .map_err(db_err)?
                    .flatten();
                if existing
                    .as_ref()
                    .and_then(as_int)
                    .is_some_and(|owner| owner != room)
                {
                    continue;
                }
            }
            conn.execute(
                "INSERT OR IGNORE INTO cpuiRemoved (_id,scope) VALUES (?1,?2)",
                params![id, room_id.unwrap_or_default()],
            )
            .map_err(db_err)?;
            conn.execute("DELETE FROM messages WHERE _id = ?1", params![id])
                .map_err(db_err)?;
        }
        Ok(())
    })();
    finish_transaction(conn, outcome)
}

fn column_names(conn: &Connection, table: &str) -> Result<HashSet<String>, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(db_err)?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(db_err)?;
    names.collect::<Result<HashSet<_>, _>>().map_err(db_err)
}

fn as_text(value: &DbValue) -> Option<String> {
    match value {
        DbValue::Text(text) => Some(text.clone()),
        DbValue::Integer(number) => Some(number.to_string()),
        DbValue::Real(number) => Some(number.to_string()),
        _ => None,
    }
}

fn as_int(value: &DbValue) -> Option<i64> {
    match value {
        DbValue::Integer(number) => Some(*number),
        DbValue::Real(number) => Some(*number as i64),
        DbValue::Text(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn parse_json(value: Option<String>) -> Value {
    value
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null)
}

/// 一页原始消息：`messages` 按时间正序还原；`cursor` 是本页最旧一行的 `(time, _id)`，
/// `raw` 是 SQL 实际返回的行数（含后续可能解析失败的行），分页与 has_older 都以它为准。
pub struct MessagePage {
    pub messages: Vec<Value>,
    pub cursor: Option<(i64, String)>,
    pub raw: usize,
}

/// 按会话分页读消息：`before` 是上一页最旧一行的 `(time, _id)`；NULL 时间按 0 参与游标。
pub fn load_messages(
    conn: &Connection,
    room_id: i64,
    before: Option<(i64, &str)>,
    limit: usize,
) -> Result<MessagePage, String> {
    let existing = column_names(conn, "messages")?;
    if !existing.contains("_id") || !existing.contains("roomId") || !existing.contains("time") {
        return Err("messages 表缺少 _id/roomId/time 列，无法读取历史".into());
    }
    let select = MESSAGE_COLUMNS
        .iter()
        .map(|column| {
            if existing.contains(*column) {
                format!("\"{column}\"")
            } else {
                format!("NULL AS \"{column}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let sql = if before.is_some() {
        format!(
            "SELECT {select} FROM messages WHERE roomId = ?1 AND (COALESCE(time, 0) < ?2 OR (COALESCE(time, 0) = ?2 AND _id < ?3)) ORDER BY COALESCE(time, 0) DESC, _id DESC LIMIT ?4"
        )
    } else {
        format!(
            "SELECT {select} FROM messages WHERE roomId = ?1 ORDER BY COALESCE(time, 0) DESC, _id DESC LIMIT ?2"
        )
    };
    let mut stmt = conn.prepare(&sql).map_err(db_err)?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let read = |row: &rusqlite::Row<'_>| -> rusqlite::Result<Vec<DbValue>> {
        (0..MESSAGE_COLUMNS.len())
            .map(|index| row.get::<_, DbValue>(index))
            .collect()
    };
    let collected: Vec<Vec<DbValue>> = match before {
        Some((time, id)) => stmt
            .query_map(params![room_id, time, id, limit], read)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?,
        None => stmt
            .query_map(params![room_id, limit], read)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?,
    };
    let raw = collected.len();
    // 游标取 SQL 页里最旧的那一行（含稍后解析失败的行），坏记录不会让翻页卡住或提前结束。
    let cursor = collected.last().and_then(|columns| {
        let id = as_text(&columns[0])?;
        if id.is_empty() {
            return None;
        }
        Some((as_int(&columns[10]).unwrap_or(0), id))
    });
    let mut messages: Vec<Value> = collected
        .iter()
        .filter_map(|columns| wire_from_columns(columns))
        .collect();
    // 数据库里按时间倒序取最近的一页，交给上层时恢复成时间正序。
    messages.reverse();
    Ok(MessagePage {
        messages,
        cursor,
        raw,
    })
}

/// 把一行数据库记录还原成 Bridge 报文形状，交给 `bridge::messages` 的同一套校验与转换。
fn wire_from_columns(columns: &[DbValue]) -> Option<Value> {
    if columns.len() < MESSAGE_COLUMNS.len() {
        return None;
    }
    let id = as_text(&columns[0])?;
    if id.is_empty() {
        return None;
    }
    let mut map = Map::new();
    map.insert("_id".into(), Value::String(id));
    if let Some(sender) = as_text(&columns[1]) {
        let value = sender
            .trim()
            .parse::<i64>()
            .map_or_else(|_| Value::String(sender), |number| json!(number));
        map.insert("senderId".into(), value);
    }
    map.insert(
        "username".into(),
        Value::String(as_text(&columns[2]).unwrap_or_default()),
    );
    map.insert(
        "content".into(),
        Value::String(as_text(&columns[3]).unwrap_or_default()),
    );
    if let Some(code) = as_text(&columns[4]) {
        let parsed = serde_json::from_str::<Value>(&code).unwrap_or(Value::String(code));
        map.insert("code".into(), parsed);
    }
    for (index, key) in [(5, "timestamp"), (6, "date"), (7, "role")] {
        if let Some(text) = as_text(&columns[index]) {
            map.insert(key.into(), Value::String(text));
        }
    }
    for (index, key) in [
        (8, "file"),
        (9, "files"),
        (11, "replyMessage"),
        (12, "at"),
        (15, "mirai"),
        (27, "button_rows"),
        (28, "emoji_reactions"),
    ] {
        let value = parse_json(as_text(&columns[index]));
        if !value.is_null() {
            map.insert(key.into(), value);
        }
    }
    if let Some(time) = as_int(&columns[10]) {
        map.insert("time".into(), json!(time));
    }
    for (index, key) in [
        (13, "deleted"),
        (14, "system"),
        (16, "reveal"),
        (17, "flash"),
        (22, "hide"),
        (26, "markdown"),
    ] {
        if let Some(number) = as_int(&columns[index]) {
            map.insert(key.into(), json!(number != 0));
        }
    }
    if let Some(title) = as_text(&columns[18]) {
        map.insert("title".into(), Value::String(title));
    }
    if let Some(room) = as_int(&columns[19]) {
        map.insert("roomId".into(), json!(room));
    }
    for (index, key) in [
        (20, "anonymousId"),
        (21, "anonymousflag"),
        (25, "recallInfo"),
    ] {
        if let Some(text) = as_text(&columns[index]) {
            map.insert(key.into(), Value::String(text));
        }
    }
    for (index, key) in [(23, "bubble_id"), (24, "subid")] {
        if let Some(number) = as_int(&columns[index]) {
            map.insert(key.into(), json!(number));
        }
    }
    Some(Value::Object(map))
}
