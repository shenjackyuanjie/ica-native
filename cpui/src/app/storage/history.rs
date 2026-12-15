//! 离线只读历史库（A07）：只以 `SQLITE_OPEN_READ_ONLY` 打开，读房间、分组与分页消息。
//! 这里没有任何写库或派发命令的路径；只读模式下的发送与模拟来信由 `model::Chat` 拦截。

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;
use serde_json::Value;

use crate::app::storage::db::{self, Flags, GroupRow, RoomRow};
use crate::bridge::messages::{self, Redactions};
use crate::chat_groups::ChatGroup;
use crate::ica::types::message::{LastMessage, Message as WireMessage};
use crate::model::{ACCENT_OTHER, ACCENT_SELF, Chat, Room};

/// 每页条数；翻页游标是当前最旧一条的 `(time, _id)`。
pub const PAGE: usize = 40;

pub struct History {
    pub uin: i64,
    conn: Connection,
    next_id: u64,
    /// 跨页共享的撤回/屏蔽键（只有 ID 与占位原因，不存原文）；晚到的页命中即遮蔽。
    redactions: Redactions,
    /// 每个会话的翻页游标：上一页 SQL 结果里最旧一行的 `(time, _id)`。
    cursors: HashMap<i64, (i64, String)>,
}

/// 只读打开一个已存在的历史库；文件不存在或不是历史库时给出可读原因，绝不创建文件。
pub fn open(path: &Path, uin: i64) -> Result<History, String> {
    if !path.is_file() {
        return Err(format!("本地历史库不存在：{}", path.display()));
    }
    let conn = db::open_reader(path)?;
    for table in ["rooms", "messages"] {
        if !db::table_exists(&conn, table)? {
            return Err(format!(
                "不是可识别的 Icalingua 历史库（缺少 {table} 表）：{}",
                path.display()
            ));
        }
    }
    Ok(History {
        uin,
        conn,
        next_id: 0,
        redactions: Redactions::default(),
        cursors: HashMap::new(),
    })
}

/// 把库里的会话、分组与首屏消息装进一个只读的 Chat。
pub fn install(chat: &mut Chat, history: History) -> Result<(), String> {
    let rows = db::load_rooms(&history.conn)?;
    let groups: Vec<ChatGroup> = db::load_groups(&history.conn)?
        .into_iter()
        .filter_map(group_from_row)
        .collect();
    let uin = history.uin;
    chat.groups.apply_server(0, groups);
    chat.rooms = rows
        .iter()
        .enumerate()
        .map(|(index, row)| room_from_row(row, index, uin))
        .collect();
    chat.selected = 0;
    chat.status = format!("只读历史库 · 账号 {uin} · 仅可浏览已同步的历史");
    chat.storage.local = Some(history);
    if !chat.rooms.is_empty() {
        fetch_local(chat, 0, false);
    }
    Ok(())
}

fn group_from_row(row: GroupRow) -> Option<ChatGroup> {
    if row.name.trim().is_empty() {
        return None;
    }
    Some(ChatGroup {
        name: row.name,
        rooms: serde_json::from_str(&row.rooms).unwrap_or_default(),
        include_all_personal: row.include_all_personal,
    })
}

fn room_from_row(row: &RoomRow, index: usize, uin: i64) -> Room {
    let remote_id = row.room_id.trim().parse::<i64>().unwrap_or(0);
    let group = remote_id < 0;
    let at = row.at.as_deref().unwrap_or("false").trim_matches('"');
    let mut room = Room {
        id: i64::try_from(index + 1).unwrap_or(i64::MAX),
        remote_id,
        account: 0,
        name: row.name.clone(),
        subtitle: if group {
            "群聊".into()
        } else {
            "好友".into()
        },
        avatar: row
            .name
            .chars()
            .next()
            .map_or_else(String::new, |c| c.to_string()),
        color: if group { ACCENT_SELF } else { ACCENT_OTHER },
        unread: usize::try_from(row.unread.max(0)).unwrap_or(0),
        pinned: row.index > 0,
        muted: row.priority < 3,
        priority: u8::try_from(row.priority.clamp(0, 255)).unwrap_or(3),
        notify_mode: u8::try_from(row.notify_mode.unwrap_or(0).clamp(0, 255)).unwrap_or(0),
        auto_download: row.auto_download,
        download_path: row.download_path.clone(),
        at_me: at == "true",
        at_all: at == "all",
        group,
        activity_ms: row.utime,
        counted_through_ms: row.utime,
        read_through_ms: row.utime,
        has_older: true,
        ..Default::default()
    };
    if let Some(raw) = row.last_message.as_deref()
        && let Ok(last) = serde_json::from_str::<LastMessage>(raw)
    {
        room.snapshot = messages::summary(&last, row.utime, Some(uin));
    }
    room
}

/// 只读模式的分页入口：`older = false` 取最近一页，`older = true` 按上一页的 SQL 游标往前取。
pub fn fetch_local(chat: &mut Chat, index: usize, older: bool) {
    match load_page(chat, index, older) {
        Ok(Some(notice)) => chat.status = notice,
        Ok(None) => {}
        Err(error) => {
            chat.status = format!("读取本地历史失败：{error}");
            if let Some(room) = chat.rooms.get_mut(index) {
                room.loading = false;
            }
        }
    }
}

fn load_page(chat: &mut Chat, index: usize, older: bool) -> Result<Option<String>, String> {
    let Some(room) = chat.rooms.get(index) else {
        return Ok(None);
    };
    if room.loading {
        return Ok(None);
    }
    let remote = room.remote_id;
    let before: Option<(i64, String)> = if older {
        // 游标记的是上一页 SQL 结果里最旧的一行，坏记录被跳过也不影响往后推进。
        let stored = chat
            .storage
            .local
            .as_ref()
            .and_then(|history| history.cursors.get(&remote).cloned());
        stored.or_else(|| {
            room.messages
                .first()
                .map(|first| (first.timestamp_ms, first.remote_id.clone()))
        })
    } else {
        // 首屏只取一次：已加载的会话不因为切窗口重读。
        if !room.messages.is_empty() {
            return Ok(None);
        }
        None
    };
    let loaded = {
        let Some(history) = chat.storage.local.as_ref() else {
            return Ok(None);
        };
        db::load_messages(
            &history.conn,
            remote,
            before.as_ref().map(|(time, id)| (*time, id.as_str())),
            PAGE,
        )?
    };
    let db::MessagePage {
        messages: raw_messages,
        cursor,
        raw,
    } = loaded;
    let uin = chat.storage.local.as_ref().map_or(0, |history| history.uin);
    // 引用原文存在引用方自己的 replyMessage 里，被引用消息可能在任何一页、甚至已被删除或正文没入库：
    // 先把库里的标记（messages 行 + 墓碑表）按 ID 登记进跨页共享的屏蔽表，再转换本页消息。
    let mut quoted: Vec<(String, Option<Flags>)> = Vec::new();
    {
        let Some(history) = chat.storage.local.as_ref() else {
            return Ok(None);
        };
        for value in &raw_messages {
            if let Some(id) = reply_id(value) {
                quoted.push((id.clone(), db::message_flags(&history.conn, &id)?));
            }
        }
    }
    let mut page: Vec<WireMessage> = Vec::with_capacity(raw_messages.len());
    let mut skipped = 0usize;
    let Some(room) = chat.rooms.get_mut(index) else {
        return Ok(None);
    };
    let Some(history) = chat.storage.local.as_mut() else {
        return Ok(None);
    };
    for (id, flags) in &quoted {
        if let Some(reason) = redaction_reason(*flags) {
            history.redactions.remember(Some(remote), id, reason);
        }
    }
    for value in &raw_messages {
        match serde_json::from_value::<WireMessage>(value.clone()) {
            Ok(wire) => {
                // 库里保留原文与撤回标记；还原到界面时走和在线模式同一套脱敏规则。
                history.redactions.record(remote, &wire);
                page.push(wire);
            }
            Err(_) => skipped += 1,
        }
    }
    messages::merge(
        room,
        page,
        Some(uin),
        &mut history.next_id,
        remote,
        &history.redactions,
    );
    // 新登记的键可能命中更早加载页里的引用正文：立刻回扫整个会话，把引用里的原文摘掉。
    history.redactions.apply(remote, room);
    match &cursor {
        Some(next) => {
            history.cursors.insert(remote, next.clone());
        }
        None => {
            history.cursors.remove(&remote);
        }
    }
    room.loading = false;
    // 是否还有更早历史按 SQL 实际返回的行数判断：个别坏记录被跳过不会把历史提前截断。
    room.has_older = raw >= PAGE && cursor.is_some();
    Ok((skipped > 0).then(|| format!("本地历史有 {skipped} 条记录无法解析，已跳过")))
}
fn reply_id(value: &Value) -> Option<String> {
    let reply = value.get("replyMessage")?;
    match reply.get("_id")? {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

/// 与 `bridge::messages::Redactions::record` 同一套口径：闪照、隐藏优先于撤回，reveal 允许显示。
fn redaction_reason(flags: Option<Flags>) -> Option<&'static str> {
    let flags = flags?;
    if flags.flash {
        Some("闪照不支持查看")
    } else if flags.hide && !flags.reveal {
        Some("消息已隐藏")
    } else if flags.deleted && !flags.reveal {
        Some("消息已撤回")
    } else {
        None
    }
}
