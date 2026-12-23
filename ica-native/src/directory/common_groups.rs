//! 共同群以所选账号的通讯录为准，不读取聊天记录，也不为查询创建会话。
use std::collections::{HashMap, HashSet};

use cpui::Ui;

use super::{
    Key, RosterState, contacts, demo, fetch_members, group_gin, load_members, member_load_slots,
    retry_members, roster_view,
};
use crate::model::Chat;

#[derive(Default)]
pub struct Query {
    candidates: Option<Vec<(i64, String)>>,
    attempts: HashSet<i64>,
    incomplete: bool,
    stamp: Option<u64>,
    matched: Vec<usize>,
    checked: usize,
    failed: usize,
}

impl Query {
    pub fn start(chat: &mut Chat, target: Key) -> Self {
        let mut query = Self::default();
        if chat.is_live() {
            let groups = chat
                .directory
                .contacts
                .get(&target.account)
                .map(|book| &book.groups);
            if groups.is_none_or(|part| !part.waiting)
                && contacts::fetch(chat, target.account, groups.is_some()).is_err()
            {
                query.incomplete = true;
            }
        }
        query
    }

    pub fn update(&mut self, chat: &mut Chat, target: Key) {
        if target.index(chat).is_none() {
            return;
        }
        if self.candidates.is_none() {
            let groups = chat
                .directory
                .contacts
                .get(&target.account)
                .map(|book| &book.groups);
            if chat.is_live() && groups.is_some_and(|part| part.waiting) {
                return;
            }
            self.incomplete |= chat.is_live() && groups.is_none_or(|part| part.failed);
            let mut groups_list = Vec::new();
            let mut present = HashSet::new();
            if let Some(part) = groups {
                for row in &part.rows {
                    if group_gin(row.remote).is_some() && present.insert(row.remote) {
                        groups_list.push((row.remote, row.name.clone()));
                    }
                }
            }
            if self.incomplete || chat.is_demo() {
                for room in &chat.rooms {
                    if room.account == target.account
                        && room.group
                        && present.insert(room.remote_id)
                    {
                        groups_list.push((room.remote_id, room.name.clone()));
                    }
                }
            }
            self.candidates = Some(groups_list);
        }
        if self.stamp == Some(chat.directory.revision()) {
            return;
        }
        let candidates = self.candidates.as_ref().unwrap();
        let account = target.account;
        let keys: HashMap<i64, (usize, Key)> = chat
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, room)| room.account == account && room.group)
            .map(|(index, room)| (room.remote_id, (index, Key::of(room))))
            .collect();
        let mut slots = member_load_slots(chat, account);
        let id = if chat.is_demo() {
            demo::member_id(target.remote)
        } else {
            target.remote
        };
        self.matched.clear();
        self.checked = 0;
        self.failed = 0;
        for (position, &(remote, _)) in candidates.iter().enumerate() {
            let local = keys.get(&remote);
            let key = local.map_or_else(|| Key::directory_group(account, remote), |&(_, key)| key);
            let roster = roster_view(chat, key);
            let state = roster.state;
            // 旧 Bridge 部分适配器在请求失败时 ACK 空数组；在线已加入群不可能没有任何成员。
            let empty = chat.is_live() && state == RosterState::Loaded && roster.rows.is_empty();
            if slots > 0
                && (empty || matches!(state, RosterState::Missing | RosterState::Failed))
                && self.attempts.insert(remote)
            {
                let queued = match local {
                    Some(&(index, _)) if empty => load_members(chat, index, true).map(|()| true),
                    Some(&(index, _)) => retry_members(chat, index, true),
                    None => fetch_members(chat, key, None).map(|()| true),
                };
                if queued == Ok(true) && !chat.is_demo() {
                    slots -= 1;
                }
            }
            let roster = roster_view(chat, key);
            match roster.state {
                RosterState::Loaded if chat.is_live() && roster.rows.is_empty() => {
                    if self.attempts.contains(&remote) {
                        self.checked += 1;
                        self.failed += 1;
                    }
                }
                RosterState::Loaded => {
                    self.checked += 1;
                    if roster.rows.iter().any(|member| member.id == id) {
                        self.matched.push(position);
                    }
                }
                RosterState::Failed | RosterState::Missing if self.attempts.contains(&remote) => {
                    self.checked += 1;
                    self.failed += 1;
                }
                _ => {}
            }
            if state == RosterState::Loading {
                self.attempts.insert(remote);
            }
        }
        self.stamp = Some(chat.directory.revision());
    }

    pub fn results(&self) -> impl Iterator<Item = (i64, &str)> {
        self.matched.iter().filter_map(|&index| {
            let (remote, name) = self.candidates.as_ref()?.get(index)?;
            Some((*remote, name.as_str()))
        })
    }
}

pub fn show(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    target: Key,
    query: &mut Option<Query>,
) -> Option<(i64, String)> {
    ui.text("共同群聊").font_semibold().text_sm();
    if chat.is_read_only() {
        ui.text("只读历史库不能查询共同群聊").text_sm().muted();
        return None;
    }
    let busy = query.as_ref().is_some_and(|scan| {
        scan.candidates
            .as_ref()
            .is_none_or(|groups| scan.checked < groups.len())
    });
    if ui
        .button(if query.is_some() {
            "重新查询共同群"
        } else {
            "查询共同群"
        })
        .small()
        .outline()
        .disabled(busy)
        .clicked()
    {
        *query = Some(Query::start(chat, target));
    }
    let scan = query.as_mut()?;
    scan.update(chat, target);
    let Some(groups) = &scan.candidates else {
        ui.text("正在加载该账号的群列表…").text_sm().muted();
        return None;
    };
    if scan.checked < groups.len() {
        ui.text(format!("正在查询群成员：{}/{}", scan.checked, groups.len()))
            .text_sm()
            .muted();
    } else if scan.incomplete || scan.failed > 0 {
        ui.text(if scan.incomplete {
            "群列表未完整取得，结果可能不全"
        } else {
            "部分群的成员名单加载失败，结果可能不全"
        })
        .text_sm()
        .muted();
    } else if scan.matched.is_empty() {
        ui.text("未找到共同群聊").text_sm().muted();
    }
    ui.flow().gap(4).children(|ui| {
        let mut jump = None;
        for (remote, name) in scan.results() {
            if ui
                .button(format!("{name} · {}", remote.unsigned_abs()))
                .outline()
                .small()
                .clicked()
            {
                jump = Some((remote, name.to_owned()));
            }
        }
        jump
    })
}
