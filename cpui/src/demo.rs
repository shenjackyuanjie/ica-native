//! 内存中的离线会话；不会申请账号、读写草稿或发起网络请求。

mod avatars;
mod feed;
pub use avatars::avatar;
mod stories;
#[cfg(test)]
#[path = "demo/tests/demo.rs"]
mod tests;

use crate::model::{Message, Room};
use chrono::{DateTime, Local, TimeDelta};
pub use feed::Feed;
use stories::{album, conversation, follow_up};

const WALK: i64 = 1;
const DEVELOPMENT: i64 = 2;
const ARCHIVE: i64 = 4;
const PAGE: u64 = 64;
const RESERVE: u64 = PAGE * 20;
const STEP: TimeDelta = TimeDelta::seconds(83);

// 每个房间拥有独立的消息编号区间。前插只消费保留区，不重排已有消息的键。
fn origin(room: i64) -> u64 {
    (room as u64) << 32
}

fn stamp(message: &mut Message, id: u64, at: DateTime<Local>) {
    message.id = id;
    message.timestamp_ms = at.timestamp_millis();
    message.time = at.format("%H:%M").to_string();
}

pub fn rooms() -> Vec<Room> {
    let now = Local::now();
    let mut rooms = stories::rooms();
    for (rank, room) in rooms.iter_mut().enumerate() {
        room.remote_id = room.id;
        room.priority = if room.muted { 1 } else { 3 };
        let end = now - TimeDelta::minutes(1 + rank as i64 * 7);
        let len = room.messages.len();
        for (index, message) in room.messages.iter_mut().enumerate() {
            let age = STEP * (len - index - 1) as i32;
            stamp(message, origin(room.id) + RESERVE + index as u64, end - age);
        }
        room.has_older = true;
    }
    rooms
}

pub fn load_older(room: &mut Room) {
    let Some(first) = room.messages.first() else {
        room.has_older = false;
        return;
    };
    let base = origin(room.id);
    let remaining = first.id.saturating_sub(base);
    let first_at = DateTime::from_timestamp_millis(first.timestamp_ms)
        .unwrap()
        .with_timezone(&Local);
    let mut messages = match room.id {
        ARCHIVE => (remaining.saturating_sub(PAGE)..remaining)
            .map(album)
            .collect(),
        _ if remaining == RESERVE => conversation(room),
        _ => Vec::new(),
    };
    let count = messages.len();
    for (index, message) in messages.iter_mut().enumerate() {
        let back = count - index;
        stamp(
            message,
            first.id - back as u64,
            first_at - STEP * back as i32,
        );
    }
    // 演示数据的总量已知；末页直接展示终点，不要求再点一次空页。
    room.has_older = room.id == ARCHIVE && remaining > PAGE;
    room.messages.splice(..0, messages);
}

pub fn incoming(room: &Room) -> Message {
    let id = room
        .messages
        .last()
        .map_or(origin(room.id) + RESERVE, |m| m.id + 1);
    let mut message = follow_up(room, id);
    stamp(&mut message, id, Local::now());
    message
}
