//! Bridge 实时事件镜像（G14）：每个身份已确认的账号写自己的 `<uin>.db`。
//! 写入失败只写可读提示到状态栏，不打断聊天，也不把错误账号的数据混进来。

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::app::storage::db::{self, GroupRow, MessageMark, RoomRow};
use crate::bridge::patch::{MessagePatch, Renewal, RenewalPatch};
use crate::ica::BridgeEvent;
use crate::model::{Chat, Room};

/// 尚未开库时最多缓存的账号事件数；超出后丢弃最旧的。
const MAX_PENDING: usize = 4096;
/// 内部事件名：删除成功 ACK 后的回放标记，不是 Bridge 事件。
const REMOVED: &str = "cpuiRemoved";

enum PendingUpdate {
    Event(String, Value),
    Renewal {
        room_id: Option<i64>,
        message_id: String,
        patch: Box<MessagePatch>,
    },
}

/// 一个账号一份库文件；`fingerprint` 记录上次落盘的房间与分组快照，没变就不写。
pub struct Mirror {
    pub dir: PathBuf,
    accounts: HashMap<i64, Account>,
    /// 库还没打开前先到的编辑/撤回/删除：按到达顺序缓存，开库后原样回放。
    pending: HashMap<i64, Vec<PendingUpdate>>,
    /// 收到过 `setAllChatGroups` 的账号：只有分组快照真的到了，才允许整表清空重写。
    groups_ready: HashSet<i64>,
}

struct Account {
    conn: Connection,
    fingerprint: Option<u64>,
}

impl Mirror {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            accounts: HashMap::new(),
            pending: HashMap::new(),
            groups_ready: HashSet::new(),
        }
    }

    /// 打开账号库；第一次打开时按到达顺序回放还没有落盘的更新。
    fn ensure(&mut self, uin: i64) -> Result<(), String> {
        if !self.accounts.contains_key(&uin) {
            let path = crate::app::storage::database_path(&self.dir, uin);
            let conn = db::open_writer(&path)?;
            self.accounts.insert(
                uin,
                Account {
                    conn,
                    fingerprint: None,
                },
            );
            if let Some(buffered) = self.pending.remove(&uin) {
                for update in buffered {
                    let account = self
                        .accounts
                        .get_mut(&uin)
                        .ok_or_else(|| "本地历史库连接丢失".to_owned())?;
                    match update {
                        PendingUpdate::Event(event, data) => {
                            apply_event(&account.conn, &event, &data)?;
                        }
                        PendingUpdate::Renewal {
                            room_id,
                            message_id,
                            patch,
                        } => {
                            db::apply_message_patch(&account.conn, room_id, &message_id, &patch)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn buffer(&mut self, uin: i64, event: &str, data: &Value) {
        let queue = self.pending.entry(uin).or_default();
        if queue.len() >= MAX_PENDING {
            queue.remove(0);
        }
        queue.push(PendingUpdate::Event(event.to_owned(), data.clone()));
    }

    fn apply_renewal(
        &mut self,
        uin: i64,
        room_id: Option<i64>,
        message_id: &str,
        patch: &MessagePatch,
    ) -> Result<(), String> {
        if let Some(account) = self.accounts.get_mut(&uin) {
            return db::apply_message_patch(&account.conn, room_id, message_id, patch);
        }
        let queue = self.pending.entry(uin).or_default();
        if queue.len() >= MAX_PENDING {
            queue.remove(0);
        }
        queue.push(PendingUpdate::Renewal {
            room_id,
            message_id: message_id.to_owned(),
            patch: Box::new(patch.clone()),
        });
        Ok(())
    }

    fn sync_snapshot(
        &mut self,
        uin: i64,
        rooms: &[RoomRow],
        groups: &[GroupRow],
    ) -> Result<(), String> {
        self.ensure(uin)?;
        // 分组快照没到之前不动分组表，也不能把空列表当成“服务端说分组空了”。
        let ready = self.groups_ready.contains(&uin);
        let stamp = snapshot_fingerprint(rooms, ready.then_some(groups));
        let account = self
            .accounts
            .get_mut(&uin)
            .ok_or_else(|| "本地历史库连接丢失".to_owned())?;
        if account.fingerprint == Some(stamp) {
            return Ok(());
        }
        db::write_snapshot(&account.conn, rooms, groups, ready)?;
        account.fingerprint = Some(stamp);
        Ok(())
    }

    fn mark_groups_ready(&mut self, uin: i64) {
        self.groups_ready.insert(uin);
    }

    fn apply(&mut self, uin: i64, event: &str, data: &Value) -> Result<(), String> {
        if matches!(event, "addMessage" | "setMessages" | "appendOlderMessages") {
            // 正文事件会触发开库（并回放之前缓存的更新），之后的正文才不会丢掉先到的撤回。
            self.ensure(uin)?;
            let account = self
                .accounts
                .get_mut(&uin)
                .ok_or_else(|| "本地历史库连接丢失".to_owned())?;
            return apply_event(&account.conn, event, data);
        }
        if let Some(account) = self.accounts.get_mut(&uin) {
            return apply_event(&account.conn, event, data);
        }
        // 库还没打开：撤回/编辑/删除先排队，等开库时按序回放，不能直接丢。
        self.buffer(uin, event, data);
        Ok(())
    }

    fn remove_ids(&mut self, uin: i64, ids: &[String]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        if let Some(account) = self.accounts.get_mut(&uin) {
            return db::remove_messages(&account.conn, ids);
        }
        self.buffer(uin, REMOVED, &json!({ "messageIds": ids }));
        Ok(())
    }
}

/// 对已打开的账号库执行一条镜像事件。
fn apply_event(conn: &Connection, event: &str, data: &Value) -> Result<(), String> {
    match event {
        "addMessage" => {
            let Some(room) = data["roomId"].as_i64() else {
                return Ok(());
            };
            let Some(message) = data.get("message") else {
                return Ok(());
            };
            db::upsert_message(conn, room, message)
        }
        "setMessages" | "appendOlderMessages" => {
            let Some(room) = data["roomId"].as_i64() else {
                return Ok(());
            };
            let Some(list) = data["messages"].as_array() else {
                return Ok(());
            };
            upsert_page(conn, room, list)
        }
        "renewMessage" => {
            let Some(renewal) = RenewalPatch::from_payload(data) else {
                return Ok(());
            };
            db::apply_message_patch(conn, renewal.room_id, &renewal.message_id, &renewal.patch)
        }
        "deleteMessage" | "hideMessage" | "revealMessage" => {
            let Some(id) = message_id(data) else {
                return Ok(());
            };
            let change = match event {
                "deleteMessage" => MessageMark::Deleted,
                "hideMessage" => MessageMark::Hidden,
                _ => MessageMark::Revealed,
            };
            db::mark_message(conn, &id, change)
        }
        // 跨端广播与本地 ACK 确认的删除都落到同一套墓碑删除上；重复到达是幂等的。
        "removeMessages" | REMOVED => {
            let Some(list) = data["messageIds"].as_array() else {
                return Ok(());
            };
            let room_id = (event == "removeMessages")
                .then(|| data["roomId"].as_i64())
                .flatten()
                .filter(|room| *room != 0);
            db::remove_messages_in_room(conn, room_id, &ids_of(list))
        }
        _ => Ok(()),
    }
}

fn ids_of(list: &[Value]) -> Vec<String> {
    list.iter()
        .filter_map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .or_else(|| value.as_i64().map(|n| n.to_string()))
        })
        .collect()
}

/// 撤回/隐藏/重新显示事件的消息 ID 有两种形状：裸字符串（账号级）或 `{roomId, messageId}`。
fn message_id(data: &Value) -> Option<String> {
    match data {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        Value::Object(map) => match map.get("messageId")? {
            Value::String(id) if !id.is_empty() => Some(id.clone()),
            Value::Number(id) => Some(id.to_string()),
            _ => None,
        },
        _ => None,
    }
}

fn upsert_page(conn: &Connection, room: i64, list: &[Value]) -> Result<(), String> {
    conn.execute_batch("BEGIN IMMEDIATE")
        .map_err(|error| format!("本地历史库错误：{error}"))?;
    let outcome = list
        .iter()
        .try_for_each(|message| db::upsert_message(conn, room, message));
    // 提交失败也回滚，避免连接停在未结束的事务里。
    db::finish_transaction(conn, outcome)
}

/// 只有真正连上 Bridge 的启动路径才调用；测试与离线演示不碰用户目录。
pub fn attach(chat: &mut Chat, dir: PathBuf) {
    chat.storage.mirror = Some(Mirror::new(dir));
}

const MIRRORED: [&str; 8] = [
    "addMessage",
    "setMessages",
    "appendOlderMessages",
    "renewMessage",
    "deleteMessage",
    "hideMessage",
    "revealMessage",
    // Bridge 在批量删除成功后向所有已认证客户端广播的事件（utils/removeMessagesHelper.ts）。
    "removeMessages",
];

/// 把一条已通过身份门禁的原始事件镜像进对应账号的库。
pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let name = event.name();
    if name == "setAllChatGroups" {
        if let Some(mirror) = chat.storage.mirror.as_mut() {
            mirror.mark_groups_ready(uin);
        }
        return;
    }
    if !MIRRORED.contains(&name) {
        return;
    }
    if name == "renewMessage" {
        let Some(renewal) = RenewalPatch::from_payload(event.payload()) else {
            return;
        };
        let outcome = {
            let Some(mirror) = chat.storage.mirror.as_mut() else {
                return;
            };
            mirror.apply_renewal(uin, renewal.room_id, &renewal.message_id, &renewal.patch)
        };
        if let Err(error) = outcome {
            chat.status = format!("本地历史同步失败：{error}");
        }
        return;
    }
    let outcome = {
        let Some(mirror) = chat.storage.mirror.as_mut() else {
            return;
        };
        let payload = event.payload();
        let data = payload.get(0).unwrap_or(payload);
        mirror.apply(uin, name, data)
    };
    if let Err(error) = outcome {
        chat.status = format!("本地历史同步失败：{error}");
    }
}

/// 已统一解析的 renewMessage 补丁：镜像只落一次，保留旧字段并按墓碑/乱序规则处理。
pub fn on_renewal(chat: &mut Chat, renewal: &Renewal) {
    let outcome = {
        let Some(mirror) = chat.storage.mirror.as_mut() else {
            return;
        };
        mirror.apply_renewal(
            renewal.uin,
            renewal.room_id,
            &renewal.message_id,
            &renewal.patch,
        )
    };
    if let Err(error) = outcome {
        chat.status = format!("本地历史同步失败：{error}");
    }
}

/// 批量删除成功回执：只把 ACK 确认删掉的 ID 从镜像里移除；跨端 removeMessages 广播走 on_event 的墓碑删除。
pub fn on_removed(chat: &mut Chat, uin: i64, ids: &[String]) {
    let outcome = {
        let Some(mirror) = chat.storage.mirror.as_mut() else {
            return;
        };
        mirror.remove_ids(uin, ids)
    };
    if let Err(error) = outcome {
        chat.status = format!("本地历史同步失败：{error}");
    }
}

/// 本地已发出/乐观应用的隐藏、恢复或撤回标记：按同一套墓碑规则立即写入当前账号镜像。
pub fn on_local_mark(chat: &mut Chat, uin: i64, id: &str, event: &str) -> Result<(), String> {
    let Some(mirror) = chat.storage.mirror.as_mut() else {
        return Ok(());
    };
    mirror.apply(uin, event, &json!({ "messageId": id }))
}

fn room_row(room: &Room) -> RoomRow {
    let last_message = room.latest().map(|message| {
        json!({
            "content": if message.recalled || message.recall_revealed { "消息已撤回" } else { message.text.as_str() },
            "timestamp": message.time,
            "username": message.author,
            "userId": message.sender_id,
        })
        .to_string()
    });
    let at = if room.at_all {
        "\"all\""
    } else if room.at_me {
        "true"
    } else {
        "false"
    };
    RoomRow {
        room_id: room.remote_id.to_string(),
        // 界面名已直接使用协议房间名；不能再剥 `[序号] `，否则真实群名会被误删前缀。
        name: room.name.clone(),
        index: i64::from(room.pinned),
        unread: i64::try_from(room.unread).unwrap_or(i64::MAX),
        priority: i64::from(room.priority),
        notify_mode: (room.notify_mode != 0).then_some(i64::from(room.notify_mode)),
        utime: room.activity_ms,
        last_message,
        at: Some(at.to_owned()),
        auto_download: room.auto_download,
        download_path: room.download_path.clone(),
    }
}

fn group_rows(groups: &[crate::chat_groups::ChatGroup]) -> Vec<GroupRow> {
    groups
        .iter()
        .enumerate()
        .map(|(index, group)| GroupRow {
            name: group.name.clone(),
            index: i64::try_from(index).unwrap_or(i64::MAX),
            rooms: serde_json::to_string(&group.rooms).unwrap_or_else(|_| "[]".into()),
            include_all_personal: group.include_all_personal,
        })
        .collect()
}

/// 房间永远参与指纹；分组只在快照就绪后参与，未就绪与空列表不会混淆。
fn snapshot_fingerprint(rooms: &[RoomRow], groups: Option<&[GroupRow]>) -> u64 {
    let mut hasher = DefaultHasher::new();
    rooms.hash(&mut hasher);
    match groups {
        Some(groups) => {
            true.hash(&mut hasher);
            groups.hash(&mut hasher);
        }
        None => false.hash(&mut hasher),
    }
    hasher.finish()
}

/// 每帧在事件分发之后调用：只有身份确认的账号才写库，按账号号隔离文件。
pub fn sync(chat: &mut Chat) {
    let Chat {
        storage,
        bridge,
        rooms,
        groups,
        status,
        ..
    } = chat;
    if storage.mirror.is_none() {
        return;
    }
    let Some(bridge) = bridge.as_ref() else {
        return;
    };
    let mut failure: Option<String> = None;
    for account in bridge.accounts() {
        let Some(uin) = bridge.account_uid(account) else {
            continue;
        };
        let room_rows: Vec<RoomRow> = rooms
            .iter()
            .filter(|room| room.account == account)
            .map(room_row)
            .collect();
        let group_rows = group_rows(groups.custom(account));
        let Some(mirror) = storage.mirror.as_mut() else {
            break;
        };
        if let Err(error) = mirror.sync_snapshot(uin, &room_rows, &group_rows) {
            failure = Some(error);
        }
    }
    if let Some(error) = failure {
        *status = format!("本地历史同步失败：{error}");
    }
}
