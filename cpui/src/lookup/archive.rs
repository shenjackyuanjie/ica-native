//! 服务端与本地检索：覆盖会话内检索(C04)、全局检索(C05)与按发送者检索(C06)。
//! 服务端分页偏移按原始行数推进，不受本地过滤影响。

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate};
use serde::Deserialize;
use serde_json::Value;

use super::seek::{self, Target};
use crate::ica::{BridgeEvent, IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Message, Room};

pub const PAGE: usize = 20;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(21);
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

#[derive(Default, Clone)]
pub struct Form {
    pub keyword: String,
    pub start: String,
    pub end: String,
}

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

#[derive(Clone)]
pub struct Hit {
    pub account: usize,
    pub room_id: i64,
    pub remote_room_id: i64,
    pub room_name: String,
    pub target: Target,
    pub remote_msg_id: String,
    pub author: String,
    pub sender_id: i64,
    pub time: i64,
    pub summary: Summary,
}

impl Hit {
    pub fn local(room: &Room, msg: &Message, keyword: &str) -> Self {
        Hit {
            account: room.account,
            room_id: room.id,
            remote_room_id: room.remote_id,
            room_name: room.name.clone(),
            target: Target::Local(msg.id),
            remote_msg_id: msg.remote_id.clone(),
            author: msg.author.clone(),
            sender_id: msg.sender_id,
            time: msg.timestamp_ms,
            summary: summary(&msg.text, msg.file.as_deref(), keyword),
        }
    }
}

#[derive(Clone)]
pub struct DateRange {
    pub start: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
}

impl DateRange {
    pub fn parse(start: &str, end: &str) -> Result<Self, &'static str> {
        let parse_one = |s: &str| {
            let s = s.trim();
            if s.is_empty() {
                return Ok(None);
            }
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .map(Some)
                .map_err(|_| "日期格式应为 YYYY-MM-DD")
        };
        let start = parse_one(start)?;
        let end = parse_one(end)?;
        if let (Some(a), Some(b)) = (start, end)
            && a > b
        {
            return Err("起始日期不能晚于结束日期");
        }
        Ok(Self { start, end })
    }

    pub fn is_unbounded(&self) -> bool {
        self.start.is_none() && self.end.is_none()
    }

    pub fn accepts(&self, time_ms: i64) -> bool {
        if self.is_unbounded() {
            return true;
        }
        if time_ms <= 0 {
            return false;
        }
        let Some(at) = DateTime::from_timestamp_millis(time_ms) else {
            return false;
        };
        let day = at.with_timezone(&Local).date_naive();
        self.start.is_none_or(|v| day >= v) && self.end.is_none_or(|v| day <= v)
    }
}

#[derive(Clone)]
pub struct Summary {
    pub text: String,
    pub emphasis: Option<std::ops::Range<usize>>,
}

// 选取包含命中词的片段。ASCII 大小写折叠不改变 UTF-8 字节偏移。
fn summary(text: &str, file: Option<&str>, keyword: &str) -> Summary {
    let find = |body: &str| {
        if keyword.is_empty() {
            None
        } else if keyword.bytes().any(|b| b.is_ascii_alphabetic()) {
            body.to_ascii_lowercase()
                .find(&keyword.to_ascii_lowercase())
        } else {
            body.find(keyword)
        }
    };
    let mut body = if text.trim().is_empty() {
        file.unwrap_or("[附件]")
    } else {
        text
    };
    let mut hit = find(body);
    if hit.is_none()
        && let Some(file) = file
        && let Some(at) = find(file)
    {
        body = file;
        hit = Some(at);
    }
    let mut text = String::new();
    let mut emphasis = None;
    let clean = |c: char| if c.is_whitespace() { ' ' } else { c };
    if let Some(at) = hit {
        let prefix = &body[..at];
        let start = if prefix.chars().nth(27).is_some() {
            text.push('…');
            prefix.char_indices().rev().nth(11).map_or(0, |(i, _)| i)
        } else {
            0
        };
        text.extend(prefix[start..].chars().map(clean));
        let begin = text.len();
        text.extend(body[at..at + keyword.len()].chars().take(180).map(clean));
        emphasis = Some(begin..text.len());
        body = &body[at + keyword.len()..];
    }
    let remaining = 180usize.saturating_sub(text.chars().count());
    text.extend(body.chars().take(remaining).map(clean));
    Summary { text, emphasis }
}

pub fn format_time(time_ms: i64) -> String {
    if time_ms <= 0 {
        return "未知时间".into();
    }
    DateTime::from_timestamp_millis(time_ms)
        .map(|dt| {
            dt.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "未知时间".into())
}

fn matches_keyword(needle: &str, text: &str, file: Option<&str>) -> bool {
    if needle.is_empty() {
        return true;
    }
    text.to_lowercase().contains(needle) || file.is_some_and(|f| f.to_lowercase().contains(needle))
}

fn demo_older_messages(room: &Room) -> Vec<Message> {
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
            crate::demo::load_older(&mut older);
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

struct PendingRoomSearch {
    account: usize,
    room_id: i64,
    remote_id: i64,
    room_name: String,
    request_id: u64,
    deadline: Instant,
}

struct RoomQuery {
    keyword: String,
    dates: DateRange,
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

    pub fn note_redacted(&mut self, msg_id: &str) {
        if msg_id.is_empty() {
            return;
        }
        self.redacted.insert(msg_id.to_owned());
        self.results.retain(|hit| hit.remote_msg_id != msg_id);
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

    fn apply_response(&mut self, room: &Room, data: &Value) {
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
            if m.deleted || m.flash || (m.hide && !m.reveal) || is_redacted_in_room(room, &m.msg_id)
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
    let demo = chat.bridge.is_none();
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
    let keyword = room
        .lookup
        .archive
        .query
        .as_ref()
        .map(|q| q.keyword.clone())
        .unwrap_or_default();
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

struct QueuedRoom {
    account: usize,
    room_id: i64,
    remote_id: i64,
    room_name: String,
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
    waiting: Option<PendingRoomSearch>,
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

    pub fn note_redacted(&mut self, remote_room_id: i64, msg_id: &str) {
        if msg_id.is_empty() {
            return;
        }
        self.redacted.insert((remote_room_id, msg_id.to_owned()));
        self.results
            .retain(|h| !(h.remote_room_id == remote_room_id && h.remote_msg_id == msg_id));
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
    let demo = chat.bridge.is_none();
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
    collected.total_rooms = if demo || keyword.is_empty() {
        chat.rooms.len()
    } else {
        targets.len()
    };
    collected.searched_rooms = if demo || keyword.is_empty() {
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
    waiting: Option<PendingRoomSearch>,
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

    pub fn note_redacted(&mut self, remote_room_id: i64, msg_id: &str) {
        if msg_id.is_empty() {
            return;
        }
        self.redacted.insert((remote_room_id, msg_id.to_owned()));
        self.results
            .retain(|h| !(h.remote_room_id == remote_room_id && h.remote_msg_id == msg_id));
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
    let demo = chat.bridge.is_none();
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
    if demo || sender_id.is_none() {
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

/// 点击任意检索结果跳转到目标会话并定位原文。
pub fn jump_to_hit(chat: &mut Chat, hit: &Hit, detached: bool) -> Option<usize> {
    let target_index = if let Some(idx) = chat.rooms.iter().position(|r| {
        r.account == hit.account && r.id == hit.room_id && r.remote_id == hit.remote_room_id
    }) {
        idx
    } else {
        chat.open_room(hit.account, hit.remote_room_id, hit.room_name.clone())
            .ok()?
    };
    if !detached && chat.selected != target_index {
        chat.select(target_index);
    }
    seek::start(chat, target_index, hit.target.clone());
    Some(target_index)
}

pub fn check_timeouts(chat: &mut Chat, index: usize) -> Option<Duration> {
    let mut min_wait: Option<Duration> = None;
    if let Some(d) = chat.rooms[index].lookup.archive.check_timeout() {
        min_wait = Some(min_wait.map_or(d, |m| m.min(d)));
    }
    if let Some(req) = &chat.rooms[index].lookup.global.waiting {
        if let Some(d) = req.deadline.checked_duration_since(Instant::now()) {
            min_wait = Some(min_wait.map_or(d, |m| m.min(d)));
        } else {
            advance_global(chat, index);
        }
    }
    if let Some(req) = &chat.rooms[index].lookup.sender.waiting {
        if let Some(d) = req.deadline.checked_duration_since(Instant::now()) {
            min_wait = Some(min_wait.map_or(d, |m| m.min(d)));
        } else if chat.rooms[index].lookup.sender.scope == SenderScope::AllRooms {
            advance_sender_all(chat, index);
        } else {
            let s = &mut chat.rooms[index].lookup.sender;
            s.waiting = None;
            s.error = Some("等待发言记录超时，请重试".into());
        }
    }
    min_wait
}

pub fn account_matches(chat: &Chat, room_account: usize, uin: i64, event: &BridgeEvent) -> bool {
    if let Ok(parsed) = event.bridge_key.parse::<usize>() {
        return room_account == parsed;
    }
    chat.account_uid(room_account) == Some(uin)
}

fn extract_redacted_id(data: &Value) -> Option<&str> {
    data.get("messageId")
        .or_else(|| data.get("msgId"))
        .or_else(|| data.get("_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let name = event.name();
    if !matches!(
        name,
        "searchMessagesResponse"
            | "memberHistoryResponse"
            | "commandFailed"
            | "hideMessage"
            | "deleteMessage"
            | "renewMessage"
    ) {
        return;
    }
    let data = event.payload().get(0).unwrap_or(event.payload());
    let remote_room = data.get("roomId").and_then(Value::as_i64);
    let mut advance_globals = Vec::new();
    let mut advance_senders = Vec::new();

    for index in 0..chat.rooms.len() {
        let room_account = chat.rooms[index].account;
        if !account_matches(chat, room_account, uin, event) {
            continue;
        }
        match name {
            "searchMessagesResponse" => {
                // 1) C04 当前会话检索
                if remote_room == Some(chat.rooms[index].remote_id) {
                    let room_snapshot = Room {
                        id: chat.rooms[index].id,
                        remote_id: chat.rooms[index].remote_id,
                        account: chat.rooms[index].account,
                        name: chat.rooms[index].name.clone(),
                        messages: chat.rooms[index].messages.clone(),
                        ..Default::default()
                    };
                    chat.rooms[index]
                        .lookup
                        .archive
                        .apply_response(&room_snapshot, data);
                }
                // 2) C05 全局检索
                if apply_global_response(&mut chat.rooms[index].lookup.global, data) {
                    advance_globals.push(index);
                }
            }
            "memberHistoryResponse" => {
                if apply_sender_response(&mut chat.rooms[index].lookup.sender, data) {
                    advance_senders.push(index);
                }
            }
            "commandFailed" => {
                let kind = data["kind"].as_str().unwrap_or_default();
                let msg = data["message"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("服务端查询失败，请重试");
                if kind == "searchMessages" {
                    let cur_remote = chat.rooms[index].remote_id;
                    let a = &mut chat.rooms[index].lookup.archive;
                    if a.loading() && remote_room == Some(cur_remote) {
                        a.fail(msg);
                    }
                    let g = &mut chat.rooms[index].lookup.global;
                    if g.waiting
                        .as_ref()
                        .is_some_and(|w| Some(w.remote_id) == remote_room)
                    {
                        g.waiting = None;
                        g.searched_rooms += 1;
                        advance_globals.push(index);
                    }
                } else if kind == "fetchMessagesBySender" {
                    let s = &mut chat.rooms[index].lookup.sender;
                    if s.waiting
                        .as_ref()
                        .is_some_and(|w| Some(w.remote_id) == remote_room)
                    {
                        s.waiting = None;
                        if s.scope == SenderScope::AllRooms {
                            s.searched_rooms += 1;
                            advance_senders.push(index);
                        } else {
                            s.error = Some(msg.into());
                        }
                    }
                }
            }
            "hideMessage" | "deleteMessage" => {
                if let Some(msg_id) = extract_redacted_id(data) {
                    let r = &mut chat.rooms[index];
                    if remote_room.is_none_or(|rid| rid == r.remote_id) {
                        r.lookup.archive.note_redacted(msg_id);
                    }
                    if let Some(rid) = remote_room {
                        r.lookup.global.note_redacted(rid, msg_id);
                        r.lookup.sender.note_redacted(rid, msg_id);
                    }
                }
            }
            "renewMessage" => {
                if let Ok(wire) = WireMessage::deserialize(data)
                    && (wire.deleted || wire.flash || (wire.hide && !wire.reveal))
                {
                    let r = &mut chat.rooms[index];
                    if remote_room.is_none_or(|rid| rid == r.remote_id) {
                        r.lookup.archive.note_redacted(&wire.msg_id);
                    }
                    if let Some(rid) = remote_room {
                        r.lookup.global.note_redacted(rid, &wire.msg_id);
                        r.lookup.sender.note_redacted(rid, &wire.msg_id);
                    }
                }
            }
            _ => {}
        }
    }

    for index in advance_globals {
        advance_global(chat, index);
    }
    for index in advance_senders {
        advance_sender_all(chat, index);
    }
}

fn apply_global_response(g: &mut GlobalSearch, data: &Value) -> bool {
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
            if m.deleted || m.flash || (m.hide && !m.reveal) {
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

fn apply_sender_response(s: &mut SenderSearch, data: &Value) -> bool {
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
        if m.deleted || m.flash || (m.hide && !m.reveal) {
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
