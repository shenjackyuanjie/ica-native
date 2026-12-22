//! 离线故事、附件和消息均为合成数据；本机草稿、偏好与分组沿用独立演示存储。

mod avatars;
mod chat;
mod feed;
mod forward;
pub mod images;
mod media;
mod rooms;
mod stories;
use crate::model::{Message, Room};
use chrono::{DateTime, Local, TimeDelta};
use stories::{album, conversation, follow_up};

pub use avatars::avatar;
pub use chat::ROOM_ID as CHAT_SAMPLE;
pub use feed::Feed;
pub use forward::install_picture as install_forward_picture;
pub use media::ID as MEDIA_SAMPLE;
pub use media::VOICE_SAMPLE;
pub use media::bundled_demo_file;

pub const WALK: i64 = 1;
pub const DEVELOPMENT: i64 = 2;
pub const LIN_ZHI: i64 = 3;
pub const ARCHIVE: i64 = 4;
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
    let stories = stories::rooms().into_iter().map(|mut room| {
        room.has_older = true;
        (room, TimeDelta::zero())
    });
    let scenes = stories.chain(rooms::scenes()).enumerate();
    scenes
        .map(|(rank, (mut room, age))| {
            room.remote_id = room.id;
            room.priority = if room.muted { 1 } else { 3 };
            let end = now - age - TimeDelta::minutes(1 + rank as i64 * 7);
            let len = room.messages.len();
            for (index, message) in room.messages.iter_mut().enumerate() {
                let age = STEP * (len - index - 1) as i32;
                stamp(message, origin(room.id) + RESERVE + index as u64, end - age);
            }
            // 日期清理和列表排序使用与最后一条消息相同的时间。
            room.activity_ms = room
                .messages
                .last()
                .map_or(0, |message| message.timestamp_ms);
            room
        })
        .chain([media::room(now)])
        .collect()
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
        chat::ROOM_ID if remaining == RESERVE => chat::older_messages(),
        _ if remaining == RESERVE => conversation(room),
        _ => Vec::new(),
    };
    // 演练场旧页跨日，便于对照当日与较早记录的时间格式。
    let page_time = if room.id == chat::ROOM_ID {
        first_at - TimeDelta::days(2)
    } else {
        first_at
    };
    let count = messages.len();
    for (index, message) in messages.iter_mut().enumerate() {
        let back = count - index;
        stamp(
            message,
            first.id - back as u64,
            page_time - STEP * back as i32,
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
    let mut message = if room.id == chat::ROOM_ID {
        chat::incoming()
    } else {
        follow_up(room, id)
    };
    stamp(&mut message, id, Local::now());
    message
}
