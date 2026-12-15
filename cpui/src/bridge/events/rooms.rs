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
    if priority <= 1 { 4 } else { 1 }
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
    rooms: &mut Vec<Room>,
    list: Vec<(WireRoom, &Value)>,
    next_room: &mut i64,
    mark_read: bool,
) -> EventEffect {
    // 单房间更新无需分配全量索引；列表刷新才建一次映射。
    let mut indices: HashMap<_, _> = if list.len() > 1 {
        rooms.iter().enumerate().map(|(i, r)| (r.id, i)).collect()
    } else {
        HashMap::new()
    };
    let single = list.len() == 1;
    let mut refresh = mark_read;
    for (wire, raw) in list {
        let state = session.rooms.entry(wire.room_id).or_insert_with(|| {
            *next_room += 1;
            Conversation {
                local_id: *next_room,
                ..Default::default()
            }
        });
        let i = *indices.entry(state.local_id).or_insert_with(|| {
            if single && let Some(i) = rooms.iter().position(|r| r.id == state.local_id) {
                return i;
            }
            refresh = true;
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
        room.mirror.bind(&session.changes, room.id, i);
        if room.activity_ms == 0
            && room.messages.is_empty()
            && session.redactions.has_masked_message(wire.room_id)
        {
            room.snapshot_floor_ms = room.snapshot_floor_ms.max(wire.utime);
        }
        room.mirror.snapshot(
            raw,
            wire.utime >= room.activity_ms,
            room.messages.is_empty() && wire.utime > room.snapshot_floor_ms,
        );
        room.suppress_auto_read = !mark_read;
        update_room(room, wire, raw, session.user);
    }
    if refresh {
        EventEffect::Refresh
    } else {
        EventEffect::Continue
    }
}

fn update_room(room: &mut Room, wire: WireRoom, raw: &Value, user: Option<i64>) {
    room.avatar = wire.room_name.chars().take(1).collect();
    // 会话名直接使用协议房间名，不展示内部 Bridge 序号前缀。
    room.name = wire.room_name;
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
    let inferred_mode = room.notify_mode == 0
        || (room.priority != wire.priority
            && room.notify_mode == notify_mode_from_priority(room.priority));
    room.priority = wire.priority;
    room.muted = wire.priority < 3;
    // 下发里没有 notifyMode 时保留本地选择（含离线时的本机设置）；只有从未确定过
    // 或旧桥只改了原先推导出的优先级时才重新推断。
    if let Some(mode) = raw
        .get("notifyMode")
        .and_then(Value::as_u64)
        .and_then(|mode| u8::try_from(mode).ok())
        .filter(|mode| (1..=4).contains(mode))
    {
        room.notify_mode = mode;
    } else if inferred_mode {
        room.notify_mode = notify_mode_from_priority(wire.priority);
    }
    if let Some(ad) = raw
        .get("autoDownload")
        .and_then(crate::ica::types::message::protocol_bool)
    {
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
        room.unread_request = None;
        // 设置增量可以在最后消息时间未变时主动标未读，不能按旧已读水位截掉。
        if room.suppress_auto_read {
            if wire.unread_count > 0 {
                room.read_through_ms = room.read_through_ms.min(wire.utime.saturating_sub(1));
            } else {
                room.manual_unread = false;
            }
        }
        let unread = if wire.utime > 0 && wire.utime <= room.read_through_ms {
            room.at_me = false;
            room.at_all = false;
            room.mirror.read();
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
        let mut mirror = crate::app::storage::RoomMirror::default();
        mirror.bind(&session.changes, id, rooms.len());
        rooms.push(Room {
            mirror,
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
