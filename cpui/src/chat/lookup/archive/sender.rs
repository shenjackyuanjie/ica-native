//! 发言人候选、会话内发言记录与跨群检索。

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::time::Instant;

use chrono::Local;
use serde::Deserialize;
use serde_json::Value;

use crate::bridge::patch::MessagePatch;
use crate::chat::lookup::archive::global::QueuedRoom;
use crate::chat::lookup::archive::hit::{DateRange, Hit, summary};
use crate::chat::lookup::archive::room::{
    NEXT_REQUEST, PAGE, PendingRoomSearch, REQUEST_TIMEOUT, demo_older_messages,
};
use crate::chat::lookup::seek::Target;
use crate::ica::{IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Message, Room};

#[derive(Default, Clone)]
pub struct SenderForm {
    pub query: String,
    pub selected_id: Option<i64>,
    pub selected_name: String,
    pub start: String,
    pub end: String,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum SenderScope {
    #[default]
    CurrentRoom,
    AllRooms,
}

struct SenderQuery {
    sender_id: Option<i64>,
    name_needle: String,
    dates: DateRange,
    snapshot: i64,
}

impl SenderQuery {
    fn accepts_msg(&self, author: &str, sender_id: i64, time_ms: i64) -> bool {
        if !self.dates.accepts(time_ms) {
            return false;
        }
        if let Some(target_id) = self.sender_id {
            if sender_id == target_id {
                return true;
            }
            // 离线演示中部分消息可能未设 sender_id，此时回退按昵称匹配。
            if sender_id == 0 && !self.name_needle.is_empty() {
                return author.to_lowercase().contains(&self.name_needle);
            }
            return false;
        }
        !self.name_needle.is_empty() && author.to_lowercase().contains(&self.name_needle)
    }
}

/// C06：按发送者检索与发言记录状态（支持当前会话与跨群）。
#[derive(Default)]
pub struct SenderSearch {
    pub form: SenderForm,
    pub scope: SenderScope,
    pub results: Vec<Hit>,
    pub more: bool,
    pub error: Option<String>,
    pub total_rooms: usize,
    pub searched_rooms: usize,
    pub stopped: bool,
    query: Option<SenderQuery>,
    offset: usize,
    queue: VecDeque<QueuedRoom>,
    pub waiting: Option<PendingRoomSearch>,
    seen_remote: HashSet<(i64, String)>,
    seen_local: HashSet<(i64, u64)>,
    redacted: HashSet<(i64, String)>,
}

impl SenderSearch {
    pub fn running(&self) -> bool {
        self.waiting.is_some() || !self.queue.is_empty()
    }

    pub fn started(&self) -> bool {
        self.query.is_some()
    }

    pub fn stop(&mut self) {
        if self.running() {
            self.queue.clear();
            self.waiting = None;
            self.stopped = true;
        }
    }

    pub fn note_revealed(&mut self, room: i64, id: &str) {
        self.redacted.remove(&(room, id.to_owned()));
    }

    pub fn note_redacted(&mut self, remote_room_id: i64, msg_id: &str) {
        if msg_id.is_empty() {
            return;
        }
        self.redacted.insert((remote_room_id, msg_id.to_owned()));
        self.results
            .retain(|h| !(h.remote_room_id == remote_room_id && h.remote_msg_id == msg_id));
    }

    pub fn note_renewed(&mut self, remote_room_id: i64, msg_id: &str, patch: &MessagePatch) {
        if msg_id.is_empty() {
            return;
        }
        let Some(content) = patch.content.as_deref() else {
            return;
        };
        let file = patch
            .files
            .as_ref()
            .and_then(|files| files.first().and_then(|f| f.name.clone()));
        for hit in &mut self.results {
            if hit.remote_room_id == remote_room_id && hit.remote_msg_id == msg_id {
                hit.summary = summary(content, file.as_deref(), "");
            }
        }
    }

    fn push_local(&mut self, room: &Room, msg: &Message) {
        if !self.seen_local.insert((room.id, msg.id)) {
            return;
        }
        if !msg.remote_id.is_empty() {
            if self
                .redacted
                .contains(&(room.remote_id, msg.remote_id.clone()))
            {
                return;
            }
            self.seen_remote.insert((room.id, msg.remote_id.clone()));
        }
        self.results.push(Hit::local(room, msg, ""));
    }
}

/// 从当前会话已加载消息收集发言人快捷候选项 `(sender_id, author)`。
pub fn known_senders(room: &Room) -> Vec<(i64, String)> {
    let mut seen_id = HashSet::new();
    let mut seen_name = HashSet::new();
    let mut list = Vec::new();
    for m in room.messages.iter().rev() {
        if m.system || m.hidden || m.author.trim().is_empty() {
            continue;
        }
        let ok = if m.sender_id > 0 {
            seen_id.insert(m.sender_id)
        } else {
            seen_name.insert(m.author.clone())
        };
        if ok {
            list.push((m.sender_id, m.author.clone()));
            if list.len() >= 12 {
                break;
            }
        }
    }
    list
}

fn resolve_sender_id(chat: &Chat, host_account: usize, form: &SenderForm) -> (Option<i64>, String) {
    let raw = form.query.trim();
    if let Ok(id) = raw.parse::<i64>()
        && id > 0
    {
        return (Some(id), form.selected_name.trim().to_lowercase());
    }
    if let Some(id) = form.selected_id
        && id > 0
        && (raw.is_empty()
            || raw == id.to_string()
            || raw.eq_ignore_ascii_case(form.selected_name.trim()))
    {
        return (Some(id), form.selected_name.trim().to_lowercase());
    }
    let needle = raw.to_lowercase();
    if needle.is_empty() {
        return (None, String::new());
    }
    let mut matched_ids = HashSet::new();
    for room in &chat.rooms {
        if room.account != host_account && chat.bridge.is_some() {
            continue;
        }
        for m in &room.messages {
            if !m.system
                && !m.hidden
                && m.sender_id > 0
                && m.author.to_lowercase().contains(&needle)
            {
                matched_ids.insert(m.sender_id);
            }
        }
    }
    let resolved = (matched_ids.len() == 1).then(|| *matched_ids.iter().next().unwrap());
    (resolved, needle)
}

/// C06：发起按发送者检索（当前会话或跨群）及分页加载。
pub fn request_sender(chat: &mut Chat, index: usize, more: bool) {
    let demo = chat.is_demo();
    // 只读历史只搜本地已加载的真实消息，不补演示历史，也不向不存在的连接派发检索。
    let local_only = demo || chat.is_read_only();
    let Some(host_account) = chat.rooms.get(index).map(|r| r.account) else {
        return;
    };
    if more {
        let can_more = chat.rooms[index].lookup.sender.more
            && !chat.rooms[index].lookup.sender.running()
            && chat.rooms[index].lookup.sender.scope == SenderScope::CurrentRoom;
        if !can_more {
            return;
        }
        if demo {
            offline_sender_more(chat, index);
            return;
        }
        dispatch_sender_current(chat, index);
        return;
    }

    let scope = chat.rooms[index].lookup.sender.scope;
    let form = chat.rooms[index].lookup.sender.form.clone();
    let dates = match DateRange::parse(&form.start, &form.end) {
        Ok(d) => d,
        Err(err) => {
            chat.rooms[index].lookup.sender.error = Some(err.into());
            return;
        }
    };
    let (sender_id, name_needle) = resolve_sender_id(chat, host_account, &form);
    if sender_id.is_none() && name_needle.is_empty() {
        chat.rooms[index].lookup.sender.error = Some("请输入发送者 QQ 号或昵称".into());
        return;
    }
    let query = SenderQuery {
        sender_id,
        name_needle,
        dates,
        snapshot: Local::now().timestamp_millis(),
    };
    let mut state = SenderSearch {
        form,
        scope,
        ..Default::default()
    };
    let mut targets: Vec<QueuedRoom> = Vec::new();
    let room_indices: Vec<usize> = match scope {
        SenderScope::CurrentRoom => vec![index],
        SenderScope::AllRooms => chat
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                (demo || r.account == host_account) && !(r.id == 0 && r.name.is_empty())
            })
            .map(|(i, _)| i)
            .collect(),
    };
    for &ri in &room_indices {
        let room = &chat.rooms[ri];
        for msg in room.messages.iter().rev() {
            if !msg.system
                && !msg.hidden
                && query.accepts_msg(&msg.author, msg.sender_id, msg.timestamp_ms)
            {
                state.push_local(room, msg);
            }
        }
        if demo {
            for msg in demo_older_messages(room).iter().rev() {
                if !msg.system
                    && !msg.hidden
                    && query.accepts_msg(&msg.author, msg.sender_id, msg.timestamp_ms)
                {
                    state.push_local(room, msg);
                }
            }
        } else if sender_id.is_some() && chat.bridge.as_ref().is_some_and(|b| b.can_dispatch(room))
        {
            targets.push(QueuedRoom {
                account: room.account,
                room_id: room.id,
                remote_id: room.remote_id,
                room_name: room.name.clone(),
            });
        }
    }
    state.results.sort_by_key(|h| std::cmp::Reverse(h.time));
    state.query = Some(query);
    if local_only || sender_id.is_none() {
        state.total_rooms = room_indices.len();
        state.searched_rooms = room_indices.len();
        chat.rooms[index].lookup.sender = state;
        return;
    }
    match scope {
        SenderScope::CurrentRoom => {
            state.total_rooms = 1;
            state.searched_rooms = 0;
            chat.rooms[index].lookup.sender = state;
            dispatch_sender_current(chat, index);
        }
        SenderScope::AllRooms => {
            state.total_rooms = targets.len();
            state.searched_rooms = 0;
            state.queue = targets.into_iter().collect();
            chat.rooms[index].lookup.sender = state;
            advance_sender_all(chat, index);
        }
    }
}

fn offline_sender_more(chat: &mut Chat, index: usize) {
    chat.rooms[index].lookup.sender.more = false;
}

fn dispatch_sender_current(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let Some(query) = room.lookup.sender.query.as_ref() else {
        return;
    };
    let Some(sender_id) = query.sender_id else {
        return;
    };
    let offset = room.lookup.sender.offset;
    let snapshot_time = query.snapshot;
    let account = room.account;
    let room_id = room.id;
    let remote_id = room.remote_id;
    let room_name = room.name.clone();
    let request_id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    chat.rooms[index].lookup.sender.waiting = Some(PendingRoomSearch {
        account,
        room_id,
        remote_id,
        room_name,
        request_id,
        deadline: Instant::now() + REQUEST_TIMEOUT,
    });
    let cmd = IcaCommand::FetchMessagesBySender {
        request_id,
        room_id: remote_id,
        sender_id,
        offset,
        snapshot_time,
    };
    if let Err(err) = chat.dispatch(index, |_| cmd) {
        let s = &mut chat.rooms[index].lookup.sender;
        s.waiting = None;
        s.error = Some(err.into());
    }
}

pub fn advance_sender_all(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let s = &mut room.lookup.sender;
    if let Some(req) = &s.waiting {
        if req.deadline > Instant::now() {
            return;
        }
        s.waiting = None;
        s.searched_rooms += 1;
    }
    let Some((sender_id, snapshot_time)) = s
        .query
        .as_ref()
        .and_then(|q| q.sender_id.map(|id| (id, q.snapshot)))
    else {
        return;
    };
    while let Some(next) = chat.rooms[index].lookup.sender.queue.pop_front() {
        let request_id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        let cmd = IcaCommand::FetchMessagesBySender {
            request_id,
            room_id: next.remote_id,
            sender_id,
            offset: 0,
            snapshot_time,
        };
        if chat.dispatch_account(next.account, cmd).is_ok() {
            chat.rooms[index].lookup.sender.waiting = Some(PendingRoomSearch {
                account: next.account,
                room_id: next.room_id,
                remote_id: next.remote_id,
                room_name: next.room_name,
                request_id,
                deadline: Instant::now() + REQUEST_TIMEOUT,
            });
            return;
        }
        chat.rooms[index].lookup.sender.searched_rooms += 1;
    }
}

pub fn apply_sender_response(s: &mut SenderSearch, data: &Value) -> bool {
    let (Some(req), Some(query)) = (&s.waiting, &s.query) else {
        return false;
    };
    let expected_offset = if s.scope == SenderScope::CurrentRoom {
        s.offset as u64
    } else {
        0
    };
    if data["requestId"].as_u64() != Some(req.request_id)
        || data["roomId"].as_i64() != Some(req.remote_id)
        || data["senderId"].as_i64() != query.sender_id
        || data["offset"].as_u64() != Some(expected_offset)
    {
        return false;
    }
    let dates = query.dates.clone();
    let req = s.waiting.take().unwrap();
    let Ok(page) = Vec::<WireMessage>::deserialize(&data["messages"]) else {
        if s.scope == SenderScope::AllRooms {
            s.searched_rooms += 1;
            return true;
        }
        s.error = Some("发言记录响应格式无效，请重试".into());
        return false;
    };
    let count = page.len();
    let before = s.seen_remote.len();
    for m in page {
        if s.redacted.contains(&(req.remote_id, m.msg_id.clone()))
            || crate::model::Visibility::from_wire(&m)
                .redaction()
                .is_some()
        {
            s.note_redacted(req.remote_id, &m.msg_id);
            continue;
        }
        let time = m.time.timestamp_millis();
        if m.msg_id.is_empty()
            || m.system
            || !dates.accepts(time)
            || !s.seen_remote.insert((req.room_id, m.msg_id.clone()))
        {
            continue;
        }
        s.results.push(Hit {
            account: req.account,
            room_id: req.room_id,
            remote_room_id: req.remote_id,
            room_name: req.room_name.clone(),
            target: Target::Remote(m.msg_id.clone()),
            remote_msg_id: m.msg_id,
            author: m.sender_name,
            sender_id: m.sender_id,
            time,
            summary: summary(
                &m.content,
                m.files.first().and_then(|f| f.name.as_deref()),
                "",
            ),
        });
    }
    s.results.sort_by_key(|h| std::cmp::Reverse(h.time));
    if s.scope == SenderScope::CurrentRoom {
        s.offset += count;
        s.more = count >= PAGE && s.seen_remote.len() > before;
        s.searched_rooms = 1;
        false
    } else {
        s.searched_rooms += 1;
        true
    }
}
