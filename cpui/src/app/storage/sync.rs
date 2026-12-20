//! Bridge 实时事件镜像（G14）：每个身份已确认的账号写自己的 `<uin>.db`。
//! 写入失败只写可读提示到状态栏，不打断聊天，也不把错误账号的数据混进来。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::app::storage::db::{self, GroupRow, MessageMark, RoomRow};
use crate::bridge::patch::{MessagePatch, Renewal};
use crate::ica::BridgeEvent;
use crate::model::{Chat, Room};

/// 每个会话代际独享的写集。键为稳定本地 ID，下标只是 O(1) 快速路径。
#[derive(Default)]
pub struct Changes {
    rooms: Rc<RefCell<HashMap<i64, usize>>>,
    groups: Option<Vec<GroupRow>>,
}

impl Changes {
    /// 记下权威分组快照，等待下一次刷盘；`raw[index].index` 保留协议序号，缺失时按展示下标补齐。
    /// 在此之前已有待写的分组行会被本次快照替换，成功落库后由 `sync` 清空。
    pub fn set_groups(&mut self, groups: &[crate::chat_groups::ChatGroup], raw: &Value) {
        self.groups = Some(group_rows(groups, raw));
    }

    /// 清空尚未落盘的房间脏行与分组快照，不删除库中已提交的数据。
    ///
    /// 这里只清空共享表而不替换队列本身；之后仍绑定该写集的旧镜像再次调用 `changed` 时，
    /// 仍可把条目写回这张表。需要让旧镜像彻底失联时应释放整个写集或重建房间模型。
    pub fn reset(&mut self) {
        self.rooms.borrow_mut().clear();
        self.groups = None;
    }
}

/// UI 模型没有的协议字段不从置顶布尔值或渲染后的文本反推。
#[derive(Default)]
pub struct RoomMirror {
    queue: Weak<RefCell<HashMap<i64, usize>>>,
    local: i64,
    slot: usize,
    index: i64,
    users: Option<String>,
    at_message_id: Option<String>,
    at_id_supplied: bool,
    notify_mode: Option<i64>,
    summary: Option<String>,
}

impl RoomMirror {
    /// 绑定当前账号代际的房间写集，并立即把该房间标脏。
    ///
    /// `local` 是跨刷新稳定的本地 ID，`slot` 只是当时的下标提示；只保留对写集的弱引用，
    /// 不延长其生命周期。写集被释放（例如账号会话整体移除）后，旧镜像调用 `changed` 才会成为无操作；
    /// 单独调用 [`Changes::reset`] 只是清表，不会自动解绑仍然存活的镜像。
    pub fn bind(&mut self, changes: &Changes, local: i64, slot: usize) {
        self.queue = Rc::downgrade(&changes.rooms);
        self.local = local;
        self.slot = slot;
        self.changed();
    }

    /// 吸收原始房间快照中界面模型无法反推的协议字段。
    ///
    /// `users` 与 `notifyMode` 仅在帧里出现时更新；只有 `fresh` 才接受 `atMessageId`
    /// （缺字段兼容旧桥，显式 null 则清空），并仅在 `summary` 时保留未脱敏的 `lastMessage` 原文。
    /// 本方法只改镜像状态；由随后刷新房间模型的路径负责标脏。
    pub fn snapshot(&mut self, raw: &Value, fresh: bool, summary: bool) {
        self.index = raw["index"].as_i64().unwrap_or_default();
        if let Some(users) = raw.get("users") {
            self.users = Some(users.to_string());
        }
        if let Some(mode) = raw["notifyMode"].as_i64() {
            self.notify_mode = Some(mode);
        }
        if fresh {
            if let Some(at) = raw.get("atMessageId") {
                self.at_id_supplied = true;
                self.at_message_id = match at {
                    Value::String(id) => Some(id.clone()),
                    Value::Number(id) => Some(id.to_string()),
                    _ => None,
                };
            }
            if summary {
                self.summary = Some(raw["lastMessage"].to_string());
            }
        }
    }

    /// 丢弃缓存的原始 `lastMessage` 并标脏。之后写库时，只有房间没有列表摘要快照且已有加载消息，
    /// 才会从最新一条可见消息重建摘要；仍有摘要快照或消息为空时该列写为空。
    pub fn drop_summary(&mut self) {
        self.summary = None;
        self.changed();
    }

    /// 记录本地已读：显式清空 `atMessageId` 并标脏，使覆盖写能区别于旧桥未提供该字段的合并写。
    pub fn read(&mut self) {
        self.at_id_supplied = true;
        self.at_message_id = None;
        self.changed();
    }

    /// 向弱引用仍存活的写集登记本房间；只记本地 ID 与位置提示，实际行内容到 `sync` 时从模型读取。
    pub fn changed(&self) {
        if let Some(queue) = self.queue.upgrade() {
            queue.borrow_mut().insert(self.local, self.slot);
        }
    }
}

pub struct Mirror {
    dir: PathBuf,
    accounts: HashMap<i64, Connection>,
}

impl Mirror {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            accounts: HashMap::new(),
        }
    }

    /// 原始事件已经过身份门禁。即使删除、撤回是第一条事件也要立即写墓碑，
    /// 不能再假定每帧有一次房间快照会顺带开库。
    fn writer(&mut self, uin: i64) -> Result<&Connection, String> {
        use std::collections::hash_map::Entry;
        match self.accounts.entry(uin) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let path = crate::app::storage::database_path(&self.dir, uin);
                Ok(entry.insert(db::open_writer(&path)?))
            }
        }
    }

    fn apply_renewal(
        &mut self,
        uin: i64,
        room_id: Option<i64>,
        id: &str,
        patch: &MessagePatch,
    ) -> Result<(), String> {
        db::apply_message_patch(self.writer(uin)?, room_id, id, patch)
    }

    fn apply(&mut self, uin: i64, event: &str, data: &Value) -> Result<(), String> {
        apply_event(self.writer(uin)?, event, data)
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
        "deleteMessage" | "hideMessage" | "revealMessage" => {
            let Some(id) =
                crate::ica::types::message::message_id(data.get("messageId").unwrap_or(data))
            else {
                return Ok(());
            };
            if data.is_object() && data["roomId"].as_i64().is_none() {
                return Ok(());
            }
            let change = match event {
                "deleteMessage" => MessageMark::Deleted,
                "hideMessage" => MessageMark::Hidden,
                _ => MessageMark::Revealed,
            };
            db::mark_message(conn, data["roomId"].as_i64(), &id, change)
        }
        // 跨端广播与本地 ACK 确认的删除都落到同一套墓碑删除上；重复到达是幂等的。
        "removeMessages" => {
            let Some(list) = data["messageIds"].as_array() else {
                return Ok(());
            };
            let room_id = data["roomId"].as_i64().filter(|room| *room != 0);
            let ids: Vec<_> = list
                .iter()
                .filter_map(crate::ica::types::message::message_id)
                .collect();
            db::remove_messages_in_room(conn, room_id, &ids)
        }
        _ => Ok(()),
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

const MIRRORED: [&str; 7] = [
    "addMessage",
    "setMessages",
    "appendOlderMessages",
    "deleteMessage",
    "hideMessage",
    "revealMessage",
    // Bridge 在批量删除成功后向所有已认证客户端广播的事件（utils/removeMessagesHelper.ts）。
    "removeMessages",
];

/// 把一条已通过身份门禁的原始事件镜像进对应账号的库。
pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let name = event.name();
    if !MIRRORED.contains(&name) {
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
pub fn on_removed(chat: &mut Chat, uin: i64, room: i64, ids: &[String]) {
    let outcome = {
        let Some(mirror) = chat.storage.mirror.as_mut() else {
            return;
        };
        mirror
            .writer(uin)
            .and_then(|conn| db::remove_messages_in_room(conn, Some(room), ids))
    };
    if let Err(error) = outcome {
        chat.status = format!("本地历史同步失败：{error}");
    }
}

/// 已确认发送的显隐操作复用服务端事件的落库规则。
pub fn on_local_mark(
    chat: &mut Chat,
    uin: i64,
    room: i64,
    id: &str,
    event: &str,
) -> Result<(), String> {
    let Some(mirror) = chat.storage.mirror.as_mut() else {
        return Ok(());
    };
    mirror.apply(uin, event, &json!({ "roomId":room,"messageId": id }))
}

fn room_row(room: &Room) -> RoomRow {
    let last_message = if room.snapshot.is_some() || room.messages.is_empty() {
        room.mirror.summary.clone()
    } else {
        room.latest()
            .filter(|m| !room.selection.revealing(&m.remote_id))
            .map(|message| {
                json!({
                    "content": message.text.as_str(),
                    "timestamp": message.time,
                    "username": message.author,
                    "userId": message.sender_id,
                })
                .to_string()
            })
    };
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
        index: room.mirror.index,
        users: room.mirror.users.clone(),
        at_message_id: room.mirror.at_message_id.clone(),
        at_id_supplied: room.mirror.at_id_supplied,
        unread: i64::try_from(room.unread).unwrap_or(i64::MAX),
        priority: i64::from(room.priority),
        notify_mode: room.mirror.notify_mode,
        utime: room.activity_ms,
        last_message,
        at: Some(at.to_owned()),
        auto_download: room.auto_download,
        download_path: room.download_path.clone(),
    }
}

fn group_rows(groups: &[crate::chat_groups::ChatGroup], raw: &Value) -> Vec<GroupRow> {
    groups
        .iter()
        .enumerate()
        .map(|(index, group)| GroupRow {
            name: group.name.clone(),
            index: raw[index]["index"].as_i64().unwrap_or(index as i64),
            rooms: serde_json::to_string(&group.rooms).unwrap_or_else(|_| "[]".into()),
            include_all_personal: group.include_all_personal,
        })
        .collect()
}

/// 只取通过身份门禁的会话写集；空帧既不遍历房间，也不构造摘要或分组行。
pub fn sync(chat: &mut Chat) {
    let (Some(mirror), Some(bridge)) = (chat.storage.mirror.as_mut(), chat.bridge.as_mut()) else {
        return;
    };
    bridge.for_each_change(|account, uin, changes| {
        let mut dirty = changes.rooms.borrow_mut();
        if dirty.is_empty() && changes.groups.is_none() {
            return;
        }
        let mut rows = Vec::with_capacity(dirty.len());
        for (&id, &hint) in dirty.iter() {
            let room = chat
                .rooms
                .get(hint)
                .filter(|r| r.id == id)
                .or_else(|| chat.rooms.iter().find(|r| r.id == id));
            if let Some(room) = room.filter(|r| r.account == account && r.remote_id != 0) {
                rows.push(room_row(room));
            }
        }
        let outcome = mirror
            .writer(uin)
            .and_then(|conn| db::write_changes(conn, &rows, changes.groups.as_deref()));
        match outcome {
            Ok(()) => {
                *dirty = HashMap::new();
                changes.groups = None;
            }
            Err(error) => chat.status = format!("本地历史同步失败：{error}"),
        }
    });
}
