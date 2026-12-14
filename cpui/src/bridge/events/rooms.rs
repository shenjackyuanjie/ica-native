//! 会话列表、房间元数据与临时会话建立。

use std::collections::{HashMap, HashSet};

use crate::bridge::events::EventEffect;
use crate::bridge::{Conversation, Session, messages};
use crate::ica::types::message::{At, NewMessage};
use crate::ica::types::room::Room as WireRoom;
use crate::model::{ACCENT_OTHER, ACCENT_SELF, Room};
use serde_json::Value;

/// Bridge 只把「提醒」折算成高优先级，其余三档一律落到 1；反向推断只能回到最接近的一档。
pub fn notify_mode_from_priority(priority: u8) -> u8 {
    if priority < 3 { 4 } else { 1 }
}

pub fn retain_rooms(
    session: &mut Session,
    account: usize,
    rooms: &mut Vec<Room>,
    list: &mut [(WireRoom, &Value)],
) -> bool {
    let keep: HashSet<_> = list.iter().map(|(r, _)| r.room_id).collect();
    session.rooms.retain(|id, _| keep.contains(id));
    let locals: HashSet<_> = session.rooms.values().map(|c| c.local_id).collect();
    let before = rooms.len();
    rooms.retain(|r| r.account != account || locals.contains(&r.id));
    let removed = rooms.len() != before;
    list.sort_by_key(|(r, _)| std::cmp::Reverse((r.index, r.utime)));
    removed
}

pub fn apply_rooms(
    session: &mut Session,
    account: usize,
    multiple: bool,
    rooms: &mut Vec<Room>,
    list: Vec<(WireRoom, &Value)>,
    next_room: &mut i64,
) -> EventEffect {
    let mut indices: HashMap<_, _> = rooms.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
    for (wire, raw) in list {
        let state = session.rooms.entry(wire.room_id).or_insert_with(|| {
            *next_room += 1;
            Conversation {
                local_id: *next_room,
                ..Default::default()
            }
        });
        let i = *indices.entry(state.local_id).or_insert_with(|| {
            rooms.push(Room {
                id: state.local_id,
                remote_id: wire.room_id,
                account,
                has_older: true,
                ..Default::default()
            });
            rooms.len() - 1
        });
        let room = &mut rooms[i];
        update_room(room, wire, raw, account, multiple, session.user);
    }
    EventEffect::Refresh
}

fn update_room(
    room: &mut Room,
    wire: WireRoom,
    raw: &Value,
    account: usize,
    multiple: bool,
    user: Option<i64>,
) {
    room.avatar = wire.room_name.chars().take(1).collect();
    room.name = if multiple {
        format!("[{account}] {}", wire.room_name)
    } else {
        wire.room_name
    };
    room.group = wire.room_id < 0;
    room.color = if room.group {
        ACCENT_SELF
    } else {
        ACCENT_OTHER
    };
    // 摘要只放在 snapshot 里给会话列表用；副标题留占位，撤回时不会残留原文。
    if room.messages.is_empty() {
        room.subtitle = if room.group { "群聊" } else { "好友" }.into();
    }
    room.pinned = wire.index > 0;
    room.priority = wire.priority;
    room.muted = wire.priority < 3;
    // 下发里没有 notifyMode 时保留本地选择（含离线时的本机设置）；只有从未确定过
    // 才按优先级推断，与 Bridge 的 notifyModeToPriority 互逆。
    if let Some(mode) = raw
        .get("notifyMode")
        .and_then(Value::as_u64)
        .and_then(|mode| u8::try_from(mode).ok())
        .filter(|mode| (1..=4).contains(mode))
    {
        room.notify_mode = mode;
    } else if room.notify_mode == 0 {
        room.notify_mode = notify_mode_from_priority(wire.priority);
    }
    if let Some(ad) = raw.get("autoDownload").and_then(Value::as_bool) {
        room.auto_download = Some(ad);
    }
    if let Some(dp) = raw.get("downloadPath").and_then(Value::as_str) {
        room.download_path = Some(dp.to_owned());
    }
    if wire.utime >= room.activity_ms {
        // 列表摘要只在会话还没有已校验消息时补位：已有历史或推送一律以 messages 为准，
        // 摘要被撤回/隐藏作废后，同一活跃时间的重放也不能把原文写回来。
        if room.messages.is_empty() && wire.utime > room.snapshot_floor_ms {
            room.snapshot = messages::summary(&wire.last_message, wire.utime, user);
        }
        room.counted_through_ms = wire.utime;
        room.activity_ms = wire.utime;
        room.at_me = matches!(wire.at, At::Bool(true));
        room.at_all = matches!(wire.at, At::All);
        let unread = if wire.utime > 0 && wire.utime <= room.read_through_ms {
            0
        } else {
            wire.unread_count as usize
        };
        room.unread = unread.max(usize::from(room.manual_unread));
    }
}

pub fn ensure_conversation(
    session: &mut Session,
    account: usize,
    new: &NewMessage,
    rooms: &mut Vec<Room>,
    next_room: &mut i64,
) -> bool {
    let mine = session.user;
    if let std::collections::hash_map::Entry::Vacant(entry) = session.rooms.entry(new.room_id) {
        *next_room += 1;
        let id = *next_room;
        entry.insert(Conversation {
            local_id: id,
            ..Default::default()
        });
        let group = new.room_id < 0;
        let name = if group || mine == Some(new.msg.sender_id) {
            "新会话".into()
        } else {
            new.msg.sender_name.clone()
        };
        rooms.push(Room {
            id,
            account,
            remote_id: new.room_id,
            avatar: name.chars().take(1).collect(),
            name,
            group,
            priority: 3,
            color: ACCENT_SELF,
            has_older: true,
            ..Default::default()
        });
        return true;
    }
    false
}
