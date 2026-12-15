//! 跨会话检索队列与服务端响应处理。

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::time::Instant;

use serde::Deserialize;
use serde_json::Value;

use crate::bridge::patch::MessagePatch;
use crate::chat::lookup::archive::hit::{DateRange, Hit, matches_keyword, summary};
use crate::chat::lookup::archive::room::{
    Form, NEXT_REQUEST, PendingRoomSearch, REQUEST_TIMEOUT, RoomQuery, demo_older_messages,
};
use crate::chat::lookup::seek::Target;
use crate::ica::{IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Message, Room};

pub struct QueuedRoom {
    pub account: usize,
    pub room_id: i64,
    pub remote_id: i64,
    pub room_name: String,
}

/// C05：全局跨会话关键词/日期检索状态。
#[derive(Default)]
pub struct GlobalSearch {
    pub form: Form,
    pub results: Vec<Hit>,
    pub error: Option<String>,
    pub total_rooms: usize,
    pub searched_rooms: usize,
    pub stopped: bool,
    query: Option<RoomQuery>,
    queue: VecDeque<QueuedRoom>,
    pub waiting: Option<PendingRoomSearch>,
    seen_remote: HashSet<(i64, String)>,
    seen_local: HashSet<(i64, u64)>,
    redacted: HashSet<(i64, String)>,
}

impl GlobalSearch {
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
        self.results.push(Hit::local(
            room,
            msg,
            self.query.as_ref().map_or("", |q| &q.keyword),
        ));
    }
}

/// C05：启动全局跨会话检索。
pub fn request_global(chat: &mut Chat, index: usize) {
    let demo = chat.is_demo();
    // 只读历史只搜本地已加载的真实消息，不补演示历史，也不向不存在的连接派发检索。
    let local_only = demo || chat.is_read_only();
    let Some(host_account) = chat.rooms.get(index).map(|r| r.account) else {
        return;
    };
    let form = chat.rooms[index].lookup.global.form.clone();
    let dates = match DateRange::parse(&form.start, &form.end) {
        Ok(d) => d,
        Err(err) => {
            chat.rooms[index].lookup.global.error = Some(err.into());
            return;
        }
    };
    let keyword = form.keyword.trim().to_owned();
    if keyword.is_empty() && dates.is_unbounded() {
        chat.rooms[index].lookup.global.error = Some("请输入关键词或选择起止日期".into());
        return;
    }
    let needle = keyword.to_lowercase();
    let mut collected = GlobalSearch {
        form,
        query: Some(RoomQuery {
            keyword: keyword.clone(),
            dates: dates.clone(),
        }),
        ..Default::default()
    };
    let mut targets: Vec<QueuedRoom> = Vec::new();
    for room in &chat.rooms {
        if room.account != host_account && !demo {
            continue;
        }
        if room.id == 0 && room.name.is_empty() && room.messages.is_empty() {
            continue;
        }
        for msg in room.messages.iter().rev() {
            if !msg.system
                && !msg.hidden
                && dates.accepts(msg.timestamp_ms)
                && matches_keyword(&needle, &msg.text, msg.file.as_deref())
            {
                collected.push_local(room, msg);
            }
        }
        if demo {
            for msg in demo_older_messages(room).iter().rev() {
                if !msg.system
                    && !msg.hidden
                    && dates.accepts(msg.timestamp_ms)
                    && matches_keyword(&needle, &msg.text, msg.file.as_deref())
                {
                    collected.push_local(room, msg);
                }
            }
        } else if !keyword.is_empty() && chat.bridge.as_ref().is_some_and(|b| b.can_dispatch(room))
        {
            targets.push(QueuedRoom {
                account: room.account,
                room_id: room.id,
                remote_id: room.remote_id,
                room_name: room.name.clone(),
            });
        }
    }
    collected.results.sort_by_key(|h| std::cmp::Reverse(h.time));
    collected.total_rooms = if local_only || keyword.is_empty() {
        chat.rooms.len()
    } else {
        targets.len()
    };
    collected.searched_rooms = if local_only || keyword.is_empty() {
        collected.total_rooms
    } else {
        0
    };
    collected.queue = targets.into_iter().collect();
    chat.rooms[index].lookup.global = collected;
    advance_global(chat, index);
}

pub fn advance_global(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let g = &mut room.lookup.global;
    if let Some(req) = &g.waiting {
        if req.deadline > Instant::now() {
            return;
        }
        g.waiting = None;
        g.searched_rooms += 1;
    }
    let Some(keyword) = g.query.as_ref().map(|q| q.keyword.clone()) else {
        return;
    };
    while let Some(next) = chat.rooms[index].lookup.global.queue.pop_front() {
        let request_id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        let cmd = IcaCommand::SearchMessages {
            room_id: next.remote_id,
            keyword: keyword.clone(),
            offset: 0,
        };
        if chat.dispatch_account(next.account, cmd).is_ok() {
            chat.rooms[index].lookup.global.waiting = Some(PendingRoomSearch {
                account: next.account,
                room_id: next.room_id,
                remote_id: next.remote_id,
                room_name: next.room_name,
                request_id,
                deadline: Instant::now() + REQUEST_TIMEOUT,
            });
            return;
        }
        chat.rooms[index].lookup.global.searched_rooms += 1;
        if chat.rooms[index].lookup.global.queue.is_empty() {
            break;
        }
    }
}

pub fn apply_global_response(g: &mut GlobalSearch, data: &Value) -> bool {
    let (Some(req), Some(query)) = (&g.waiting, &g.query) else {
        return false;
    };
    if data["roomId"].as_i64() != Some(req.remote_id)
        || data["keyword"].as_str() != Some(&query.keyword)
        || data["offset"].as_u64() != Some(0)
    {
        return false;
    }
    let dates = query.dates.clone();
    let keyword = query.keyword.clone();
    let req = g.waiting.take().unwrap();
    g.searched_rooms += 1;
    if let Ok(page) = Vec::<WireMessage>::deserialize(&data["messages"]) {
        for m in page {
            if g.redacted.contains(&(req.remote_id, m.msg_id.clone()))
                || crate::model::Visibility::from_wire(&m)
                    .redaction()
                    .is_some()
            {
                g.note_redacted(req.remote_id, &m.msg_id);
                continue;
            }
            let time = m.time.timestamp_millis();
            if m.msg_id.is_empty()
                || m.system
                || !dates.accepts(time)
                || !g.seen_remote.insert((req.room_id, m.msg_id.clone()))
            {
                continue;
            }
            g.results.push(Hit {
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
                    &keyword,
                ),
            });
        }
        g.results.sort_by_key(|h| std::cmp::Reverse(h.time));
    }
    true
}
