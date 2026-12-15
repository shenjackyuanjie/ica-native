//! 会话、全局和发言人检索共用查询快照。编辑表单不影响在途请求或下一页。

use std::collections::HashSet;

use super::hit::{DateRange, Hit, matches_keyword};
use super::page::{Page, Pending};
use super::sender::{SenderScope, resolve_sender_id};
use crate::bridge::messages::Redactions;
use crate::chat::lookup::{Lookup, Tab};
use crate::model::{Chat, Message, Room};

#[derive(Default)]
pub struct Form {
    pub keyword: String,
    pub start: String,
    pub end: String,
}

#[derive(Default)]
pub struct Archive {
    pub form: Form,
    pub results: Vec<Hit>,
    pub more: bool,
    pub stopped: bool,
    pub error: Option<String>,
    pub waiting: Option<Pending>,
    // 未使用检索的会话不分配三份分页、去重和遮蔽索引。
    pub query: Option<Box<Query>>,
}

pub struct Query {
    pub account: usize,
    pub generation: u64,
    pub room: Option<i64>,
    pub keyword: String,
    pub needle: String,
    pub dates: DateRange,
    pub sender_id: Option<i64>,
    pub name: String,
    pub snapshot: i64,
    pub page: Page,
    pub seen: HashSet<(i64, String)>,
    pub redacted: Redactions,
}

impl Query {
    fn new(chat: &Chat, index: usize, tab: Tab, form: &Form) -> Result<Self, &'static str> {
        let host = &chat.rooms[index];
        let account = host.account;
        let filter = &host.lookup.sender_filter;
        let dates = DateRange::parse(&form.start, &form.end)?;
        let keyword = form.keyword.trim().to_owned();
        let (sender_id, name) = if tab == Tab::Sender {
            let sender = resolve_sender_id(chat, account, filter);
            if sender.0.is_none() && sender.1.is_empty() {
                return Err("请输入发送者 QQ 号或昵称");
            }
            sender
        } else {
            if keyword.is_empty() && dates.is_unbounded() {
                return Err("请输入关键词或选择起止日期");
            }
            (None, String::new())
        };
        let all =
            tab == Tab::Global || (tab == Tab::Sender && filter.scope == SenderScope::AllRooms);
        Ok(Self {
            account,
            generation: chat.bridge.as_ref().map_or(0, |b| b.generation(account)),
            room: (!all).then_some(host.remote_id),
            needle: keyword.to_lowercase(),
            keyword,
            dates,
            sender_id,
            name,
            snapshot: chrono::Local::now().timestamp_millis(),
            page: Page::default(),
            seen: HashSet::new(),
            redacted: Redactions::default(),
        })
    }

    pub fn blocked(&self, chat: &Chat, remote: i64, id: &str) -> bool {
        self.redacted.reason(remote, id).is_some()
            || chat
                .bridge
                .as_ref()
                .and_then(|b| b.redactions(self.account))
                .is_some_and(|redactions| redactions.reason(remote, id).is_some())
    }

    pub fn local_hit(&mut self, chat: &Chat, room: &Room, msg: &Message) -> Option<Hit> {
        if msg.system
            || msg.hidden
            || msg.visibility.redaction().is_some()
            || !self.dates.accepts(msg.timestamp_ms)
            || !matches_keyword(&self.needle, &msg.text, msg.file.as_deref())
        {
            return None;
        }
        let by_name = || !self.name.is_empty() && msg.author.to_lowercase().contains(&self.name);
        let sender_matches = match self.sender_id {
            Some(id) => msg.sender_id == id || (chat.is_demo() && msg.sender_id == 0 && by_name()),
            None => self.name.is_empty() || by_name(),
        };
        if !sender_matches
            || (!msg.remote_id.is_empty()
                && (self.blocked(chat, room.remote_id, &msg.remote_id)
                    || !self.seen.insert((room.remote_id, msg.remote_id.clone()))))
        {
            return None;
        }
        Some(Hit::local(room, msg, &self.keyword))
    }
}

impl Archive {
    pub fn running(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn started(&self) -> bool {
        self.query.is_some()
    }

    pub fn stop(&mut self) {
        if self.waiting.take().is_some() {
            self.stopped = true;
            self.more = false;
        }
    }

    pub fn fail(&mut self, reason: impl Into<String>) {
        self.waiting = None;
        self.error = Some(reason.into());
    }

    pub fn sort(&mut self) {
        self.results.sort_by_key(|h| std::cmp::Reverse(h.time));
    }

    fn start(&mut self, chat: &Chat, index: usize, tab: Tab) -> Result<(), &'static str> {
        let mut query = Query::new(chat, index, tab, &self.form)?;
        self.results.clear();
        self.more = false;
        self.stopped = false;
        let rooms = if query.room.is_some() {
            std::slice::from_ref(&chat.rooms[index])
        } else {
            &chat.rooms
        };
        for room in rooms {
            if room.account != query.account && !chat.is_demo() {
                continue;
            }
            let older = if chat.is_demo() {
                demo_older_messages(room)
            } else {
                Vec::new()
            };
            for msg in room.messages.iter().rev().chain(older.iter().rev()) {
                if let Some(hit) = query.local_hit(chat, room, msg) {
                    self.results.push(hit);
                }
            }
        }
        self.sort();
        self.query = Some(Box::new(query));
        Ok(())
    }
}

pub fn state(lookup: &mut Lookup, tab: Tab) -> &mut Archive {
    match tab {
        Tab::Room => &mut lookup.archive,
        Tab::Global => &mut lookup.global,
        Tab::Sender => &mut lookup.sender,
        Tab::Roam => unreachable!(),
    }
}

pub fn request(chat: &mut Chat, index: usize, tab: Tab, more: bool) {
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let current = state(&mut room.lookup, tab);
    if more && (!current.more || current.running()) {
        return;
    }
    // 暂借检索状态，其余会话和消息均原地读取。
    let mut search = std::mem::take(current);
    search.error = None;
    search.waiting = None;
    if !more && let Err(reason) = search.start(chat, index, tab) {
        search.fail(reason);
    } else if chat.is_live() {
        search.dispatch(chat, index);
    }
    *state(&mut chat.rooms[index].lookup, tab) = search;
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
            crate::app::demo::load_older(&mut older);
            if !older.has_older {
                break;
            }
        }
        older.messages.pop();
    }
    older.messages
}
