//! Bridge 一次返回一个完整部件。两个部件独立完成，失败时保留上次成功的列表。
use crate::ica::types::contact::{FriendContact, GroupContact};
use serde::Deserialize;

use std::collections::HashSet;

use serde_json::Value;

use crate::ica::IcaCommand;
use crate::model::Chat;

pub struct Contact {
    pub remote: i64,
    pub name: String,
    pub original: String,
    pub remark: String,
    search: String,
}
impl Contact {
    fn new(remote: i64, name: String, original: String, remark: String) -> Self {
        let search =
            format!("{}\n{name}\n{original}\n{remark}", remote.unsigned_abs()).to_lowercase();
        Self {
            remote,
            name,
            original,
            remark,
            search,
        }
    }
    pub fn matches(&self, query: &str) -> bool {
        self.search.contains(query)
    }
    fn parse(value: &Value, groups: bool) -> Option<Self> {
        if groups {
            let g = GroupContact::deserialize(value).ok()?;
            if g.group_id <= 0 {
                return None;
            }
            Some(Self::new(
                g.room_id(),
                g.display_name(),
                g.group_name,
                g.group_remark,
            ))
        } else {
            let f = FriendContact::deserialize(value).ok()?;
            if f.uin <= 0 {
                return None;
            }
            Some(Self::new(f.room_id(), f.display_name(), f.nick, f.remark))
        }
    }
}

#[derive(Default)]
pub struct Part {
    pub rows: Vec<Contact>,
    pub waiting: bool,
    pub failed: bool,
}
#[derive(Default)]
pub struct Book {
    pub friends: Part,
    pub groups: Part,
    request: u64,
}
impl Book {
    pub fn part(&self, groups: bool) -> &Part {
        if groups { &self.groups } else { &self.friends }
    }
    pub fn receive(&mut self, data: &Value, failed: bool) {
        if data["requestId"].as_u64() != Some(self.request) {
            return;
        }
        let (part, groups) = match data["part"].as_str() {
            Some("friends") => (&mut self.friends, false),
            Some("groups") => (&mut self.groups, true),
            _ => return,
        };
        if !part.waiting {
            return;
        }
        part.waiting = false;
        part.failed = true;
        let Some(items) = data["items"].as_array().filter(|_| !failed) else {
            return;
        };
        let mut seen = HashSet::new();
        let mut rows: Vec<_> = items
            .iter()
            .filter_map(|v| Contact::parse(v, groups))
            .filter(|c| seen.insert(c.remote))
            .collect();
        if rows.is_empty() && !items.is_empty() {
            return;
        }
        rows.sort_by_cached_key(|c| (c.name.to_lowercase(), c.remote));
        part.rows = rows;
        part.failed = false;
    }
}

pub fn fetch(chat: &mut Chat, account: usize, refresh: bool) -> Result<(), &'static str> {
    if !refresh && chat.directory.contacts.contains_key(&account) {
        return Ok(());
    }
    if chat.bridge.is_none() {
        let mut book = Book::default();
        for room in chat.rooms.iter().filter(|r| r.account == account) {
            let part = if room.group {
                &mut book.groups
            } else {
                &mut book.friends
            };
            part.rows.push(Contact::new(
                room.remote_id,
                room.name.clone(),
                room.name.clone(),
                String::new(),
            ));
        }
        chat.directory.contacts.insert(account, book);
        return Ok(());
    }
    let request_id = chat.directory.request();
    chat.dispatch_account(account, IcaCommand::FetchContacts { request_id })?;
    let book = chat.directory.contacts.entry(account).or_default();
    book.request = request_id;
    for part in [&mut book.friends, &mut book.groups] {
        part.waiting = true;
        part.failed = false;
    }
    Ok(())
}
