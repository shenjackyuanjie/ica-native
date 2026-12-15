//! 当前会话检索、分页与本地历史匹配。

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use crate::bridge::patch::MessagePatch;
use crate::chat::lookup::archive::hit::{DateRange, Hit, matches_keyword, summary};
use crate::chat::lookup::seek::Target;
use crate::ica::{IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Message, Room};

pub const PAGE: usize = 20;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(21);
pub static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

#[derive(Default, Clone)]
pub struct Form {
    pub keyword: String,
    pub start: String,
    pub end: String,
}

pub fn demo_older_messages(room: &Room) -> Vec<Message> {
    let mut older = Room {
        id: room.id,
        remote_id: room.remote_id,
        account: room.account,
        name: room.name.clone(),
        group: room.group,
        ..Default::default()
    };
    if room.has_older
        && let Some(first) = room.messages.first()
    {
        older.messages.push(Message {
            id: first.id,
            timestamp_ms: first.timestamp_ms,
            ..Default::default()
        });
        for _ in 0..20 {
            crate::app::demo::load_older(&mut older);
            if !older.has_older {
                break;
            }
        }
        older.messages.pop();
    }
    older.messages
}

fn is_redacted_in_room(room: &Room, remote_msg_id: &str) -> bool {
    if remote_msg_id.is_empty() {
        return false;
    }
    room.messages
        .iter()
        .any(|m| m.remote_id == remote_msg_id && (m.system || m.hidden))
}

pub struct PendingRoomSearch {
    pub account: usize,
    pub room_id: i64,
    pub remote_id: i64,
    pub room_name: String,
    pub request_id: u64,
    pub deadline: Instant,
}

pub struct RoomQuery {
    pub keyword: String,
    pub dates: DateRange,
}

/// C04：会话内关键词/日期检索状态。
#[derive(Default)]
pub struct Archive {
    pub form: Form,
    pub results: Vec<Hit>,
    pub more: bool,
    pub error: Option<String>,
    query: Option<RoomQuery>,
    offset: usize,
    waiting: Option<PendingRoomSearch>,
    seen_remote: HashSet<String>,
    seen_local: HashSet<u64>,
    redacted: HashSet<String>,
}

impl Archive {
    pub fn clear_search(&mut self) {
        let redacted = std::mem::take(&mut self.redacted);
        *self = Self {
            redacted,
            ..Self::default()
        };
    }

    pub fn loading(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn started(&self) -> bool {
        self.query.is_some()
    }

    pub fn check_timeout(&mut self) -> Option<Duration> {
        let remaining = self
            .waiting
            .as_ref()?
            .deadline
            .checked_duration_since(Instant::now());
        if remaining.is_none() {
            self.fail("等待搜索结果超时，请重试");
        }
        remaining
    }

    pub fn fail(&mut self, reason: impl Into<String>) {
        self.waiting = None;
        self.error = Some(reason.into());
    }

    pub fn note_revealed(&mut self, id: &str) {
        self.redacted.remove(id);
    }

    pub fn note_redacted(&mut self, msg_id: &str) {
        if msg_id.is_empty() {
            return;
        }
        self.redacted.insert(msg_id.to_owned());
        self.results.retain(|hit| hit.remote_msg_id != msg_id);
    }

    pub fn note_renewed(&mut self, remote_room_id: i64, msg_id: &str, patch: &MessagePatch) {
        if msg_id.is_empty() {
            return;
        }
        let Some(content) = patch.content.as_deref() else {
            return;
        };
        let keyword = self.query.as_ref().map_or_default(|q| q.keyword.clone());
        let needle = keyword.to_lowercase();
        let file = patch
            .files
            .as_ref()
            .and_then(|files| files.first().and_then(|f| f.name.clone()));
        if !matches_keyword(&needle, content, file.as_deref()) {
            self.results.retain(|hit| {
                !(hit.remote_room_id == remote_room_id && hit.remote_msg_id == msg_id)
            });
            return;
        }
        for hit in &mut self.results {
            if hit.remote_room_id == remote_room_id && hit.remote_msg_id == msg_id {
                hit.summary = summary(content, file.as_deref(), &keyword);
            }
        }
    }

    fn push_local(&mut self, room: &Room, msg: &Message) {
        if !self.seen_local.insert(msg.id) {
            return;
        }
        if !msg.remote_id.is_empty() {
            if self.redacted.contains(&msg.remote_id) {
                return;
            }
            self.seen_remote.insert(msg.remote_id.clone());
        }
        self.results.push(Hit::local(
            room,
            msg,
            self.query.as_ref().map_or("", |q| &q.keyword),
        ));
    }

    pub fn apply_response(&mut self, room: &Room, data: &Value) {
        let (Some(req), Some(query)) = (&self.waiting, &self.query) else {
            return;
        };
        if req.deadline <= Instant::now() {
            self.fail("等待搜索结果超时，请重试");
            return;
        }
        if data["roomId"].as_i64() != Some(req.remote_id)
            || data["keyword"].as_str() != Some(&query.keyword)
            || data["offset"].as_u64() != Some(self.offset as u64)
        {
            return;
        }
        let dates = query.dates.clone();
        let keyword = query.keyword.clone();
        let Ok(page) = Vec::<WireMessage>::deserialize(&data["messages"]) else {
            self.fail("搜索响应格式无效，请重试");
            return;
        };
        self.waiting = None;
        let count = page.len();
        let before = self.seen_remote.len();
        for m in &page {
            if crate::model::Visibility::from_wire(m).redaction().is_some()
                || is_redacted_in_room(room, &m.msg_id)
            {
                self.note_redacted(&m.msg_id);
                self.seen_remote.insert(m.msg_id.clone());
            }
        }
        for m in page {
            let time = m.time.timestamp_millis();
            if m.msg_id.is_empty()
                || self.redacted.contains(&m.msg_id)
                || !self.seen_remote.insert(m.msg_id.clone())
                || m.system
                || !dates.accepts(time)
            {
                continue;
            }
            self.results.push(Hit {
                account: room.account,
                room_id: room.id,
                remote_room_id: room.remote_id,
                room_name: room.name.clone(),
                target: Target::Remote(m.msg_id.clone()),
                remote_msg_id: m.msg_id,
                author: m.sender_name,
                sender_id: m.sender_id,
                time,
                summary: summary(
                    &m.content,
                    m.files.first().and_then(|f| f.name.as_deref()),
                    &keyword,
                ),
            });
        }
        self.results.sort_by_key(|h| std::cmp::Reverse(h.time));
        self.offset += count;
        self.more = count >= PAGE && self.seen_remote.len() > before;
    }
}

/// C04：发起当前会话关键词/日期检索（或加载下一页）。
pub fn request_room(chat: &mut Chat, index: usize, more: bool) {
    let demo = chat.is_demo();
    let read_only = chat.is_read_only();
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let a = &mut room.lookup.archive;
    if a.loading() || (more && !a.more) {
        return;
    }
    a.error = None;
    if !more {
        let dates = match DateRange::parse(&a.form.start, &a.form.end) {
            Ok(d) => d,
            Err(err) => {
                a.fail(err);
                return;
            }
        };
        let keyword = a.form.keyword.trim().to_owned();
        if keyword.is_empty() && dates.is_unbounded() {
            a.fail("请输入关键词或选择起止日期");
            return;
        }
        a.query = Some(RoomQuery {
            keyword: keyword.clone(),
            dates,
        });
        a.offset = 0;
        a.results.clear();
        a.seen_remote.clear();
        a.seen_local.clear();
        a.more = false;
    }

    if demo {
        offline_room(room);
        return;
    }

    if !more {
        collect_local_room(room);
    }
    // 只读历史只搜已加载的真实消息：不补演示历史，也不向不存在的连接派发服务端检索。
    if read_only {
        return;
    }
    let keyword = room
        .lookup
        .archive
        .query
        .as_ref()
        .map_or_default(|q| q.keyword.clone());
    if keyword.is_empty() {
        // 纯日期筛选使用本地已加载记录完成。
        return;
    }
    let offset = room.lookup.archive.offset;
    let account = room.account;
    let room_id = room.id;
    let remote_id = room.remote_id;
    let room_name = room.name.clone();
    let request_id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    room.lookup.archive.waiting = Some(PendingRoomSearch {
        account,
        room_id,
        remote_id,
        room_name,
        request_id,
        deadline: Instant::now() + REQUEST_TIMEOUT,
    });
    let cmd = IcaCommand::SearchMessages {
        room_id: remote_id,
        keyword,
        offset,
    };
    if let Err(err) = chat.dispatch(index, |_| cmd) {
        chat.rooms[index].lookup.archive.fail(err);
    }
}

fn collect_local_room(room: &mut Room) {
    let Some(query) = room.lookup.archive.query.as_ref() else {
        return;
    };
    let needle = query.keyword.to_lowercase();
    let dates = query.dates.clone();
    let matched: Vec<Message> = room
        .messages
        .iter()
        .rev()
        .filter(|m| {
            !m.system
                && !m.hidden
                && dates.accepts(m.timestamp_ms)
                && matches_keyword(&needle, &m.text, m.file.as_deref())
        })
        .cloned()
        .collect();
    let room_meta = Room {
        id: room.id,
        remote_id: room.remote_id,
        account: room.account,
        name: room.name.clone(),
        ..Default::default()
    };
    for m in &matched {
        room.lookup.archive.push_local(&room_meta, m);
    }
    room.lookup
        .archive
        .results
        .sort_by_key(|h| std::cmp::Reverse(h.time));
}

fn offline_room(room: &mut Room) {
    let older = demo_older_messages(room);
    let Some(query) = room.lookup.archive.query.as_ref() else {
        return;
    };
    let needle = query.keyword.to_lowercase();
    let dates = query.dates.clone();
    let offset = room.lookup.archive.offset;
    let mut matches = room
        .messages
        .iter()
        .rev()
        .chain(older.iter().rev())
        .filter(|m| {
            !m.system
                && !m.hidden
                && dates.accepts(m.timestamp_ms)
                && matches_keyword(&needle, &m.text, m.file.as_deref())
        })
        .skip(offset);
    let picked: Vec<Message> = matches.by_ref().take(PAGE).cloned().collect();
    let more = matches.next().is_some();
    let room_meta = Room {
        id: room.id,
        remote_id: room.remote_id,
        account: room.account,
        name: room.name.clone(),
        ..Default::default()
    };
    for m in &picked {
        room.lookup.archive.push_local(&room_meta, m);
        room.lookup.archive.offset += 1;
    }
    room.lookup
        .archive
        .results
        .sort_by_key(|h| std::cmp::Reverse(h.time));
    room.lookup.archive.more = more;
}
