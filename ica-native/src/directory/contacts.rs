//! Bridge 一次返回一个完整部件。两个部件独立完成，失败时保留上次成功的列表。
use crate::ica::types::contact::{FriendContact, GroupContact};
use serde::Deserialize;

use std::collections::HashSet;

use serde_json::Value;

use crate::directory::demo;
use crate::ica::IcaCommand;
use crate::model::Chat;

pub struct Contact {
    pub remote: i64,
    pub name: String,
    pub original: String,
    pub remark: String,
    member_count: Option<usize>,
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
            member_count: None,
            search,
        }
    }
    pub fn matches(&self, query: &str) -> bool {
        self.search.contains(query)
    }
    pub fn set_remark(&mut self, remark: String) {
        *self = Self {
            member_count: self.member_count,
            ..Self::new(
                self.remote,
                display_name(self.remote, &self.original, &remark),
                self.original.clone(),
                remark,
            )
        };
    }
    pub fn parse(value: &Value, groups: bool) -> Option<Self> {
        if groups {
            let g = GroupContact::deserialize(value).ok()?;
            if g.group_id <= 0 {
                return None;
            }
            let mut contact =
                Self::new(g.room_id(), g.display_name(), g.group_name, g.group_remark);
            contact.member_count = g
                .member_count
                .and_then(|count| usize::try_from(count).ok())
                .filter(|&count| count > 0);
            Some(contact)
        } else {
            let f = FriendContact::deserialize(value).ok()?;
            if f.uin <= 0 {
                return None;
            }
            Some(Self::new(f.room_id(), f.display_name(), f.nick, f.remark))
        }
    }
}

pub fn display_name(remote: i64, original: &str, remark: &str) -> String {
    [remark.trim(), original.trim()]
        .into_iter()
        .find(|value| !value.is_empty())
        .map_or_else(|| remote.unsigned_abs().to_string(), str::to_owned)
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
    pub fn part_mut(&mut self, groups: bool) -> &mut Part {
        if groups {
            &mut self.groups
        } else {
            &mut self.friends
        }
    }
    /// 成功收到群列表时返回各群的成员数（缺失为 None），供目录缓存更新；
    /// 好友部件、失败或过期请求返回 None。
    pub fn receive(&mut self, data: &Value, failed: bool) -> Option<Vec<(i64, Option<usize>)>> {
        if data["requestId"].as_u64() != Some(self.request) {
            return None;
        }
        let (part, groups) = match data["part"].as_str() {
            Some("friends") => (&mut self.friends, false),
            Some("groups") => (&mut self.groups, true),
            _ => return None,
        };
        if !part.waiting {
            return None;
        }
        part.waiting = false;
        part.failed = true;
        let items = data["items"].as_array().filter(|_| !failed)?;
        let mut seen = HashSet::new();
        let mut rows: Vec<_> = items
            .iter()
            .filter_map(|v| Contact::parse(v, groups))
            .filter(|c| seen.insert(c.remote))
            .collect();
        if rows.is_empty() && !items.is_empty() {
            return None;
        }
        let counts = groups.then(|| {
            rows.iter()
                .map(|contact| (contact.remote, contact.member_count))
                .collect()
        });
        rows.sort_by_cached_key(|c| (c.name.to_lowercase(), c.remote));
        part.rows = rows;
        part.failed = false;
        counts
    }
}

pub fn fetch(chat: &mut Chat, account: usize, refresh: bool) -> Result<(), &'static str> {
    if !refresh && chat.directory.contacts.contains_key(&account) {
        return Ok(());
    }
    if chat.is_demo() {
        let mut book = Book::default();
        let (id, name, remark) = demo::CONTACT_ONLY;
        for room in chat.rooms.iter().filter(|r| r.account == account) {
            if room.group {
                book.groups.rows.push(Contact::new(
                    room.remote_id,
                    room.name.clone(),
                    room.name.clone(),
                    String::new(),
                ));
            } else {
                let member = demo::member_id(room.remote_id);
                if member != id {
                    book.friends.rows.push(Contact::new(
                        member,
                        room.name.clone(),
                        room.name.clone(),
                        String::new(),
                    ));
                }
            }
        }
        if account == 0 {
            book.friends
                .rows
                .push(Contact::new(id, name.into(), name.into(), remark.into()));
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
