//! 侧栏和会话列表共用的分组规则。账号内用协议房间号，列表返回全局 UI 下标。

mod storage;
#[cfg(test)]
#[path = "groups/tests/groups.rs"]
mod tests;

use crate::chat_groups::{ChatGroup, ChatGroups};
use crate::model::Room;
use std::collections::HashMap;
use storage::Store;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Group,
    Private,
    Custom(usize),
}

#[derive(Default)]
struct AccountGroups {
    server: Vec<ChatGroup>,
    local: Option<ChatGroups>,
    store: Store,
    selected: Filter,
    revision: u64,
}

impl AccountGroups {
    fn custom(&self) -> &[ChatGroup] {
        self.local
            .as_ref()
            .map_or(&self.server, |data| &data.groups)
    }

    // 协议没有独立 ID。服务端重排时按名称保留选中组，不能误选同下标的另一组。
    fn refresh(&mut self, update: impl FnOnce(&mut Self)) {
        let previous = match self.selected {
            Filter::Custom(i) => self.custom().get(i).map(|g| g.name.clone()),
            _ => None,
        };
        update(self);
        if let Some(name) = previous {
            self.selected = self
                .custom()
                .iter()
                .position(|g| g.name == name)
                .map_or(Filter::All, Filter::Custom);
        }
    }
}

pub struct Groups {
    accounts: HashMap<usize, AccountGroups>,
    generation: u64,
    pub notify_level: u8,
    pub mute_all: bool,
    pub disable_chat_group: bool,
    pub disable_chat_group_dot: bool,
    pub count_messages: bool,
    pub hide_chat_group_sidebar: bool,
}

impl Default for Groups {
    fn default() -> Self {
        Self {
            accounts: HashMap::new(),
            generation: 0,
            notify_level: 3,
            mute_all: false,
            disable_chat_group: false,
            disable_chat_group_dot: false,
            count_messages: false,
            hide_chat_group_sidebar: false,
        }
    }
}

impl Groups {
    pub fn demo(rooms: &[Room]) -> Self {
        let mut groups = Self::default();
        let mut seed = vec![
            ChatGroup::new("光影", vec![1, 3, 4]),
            ChatGroup::new("工作台", vec![2, 7, 9]),
            ChatGroup::new("慢生活", vec![5, 6, 8]),
            ChatGroup::new("出行", vec![1, 5, 10]),
            ChatGroup {
                include_all_personal: true,
                ..ChatGroup::new("小聚", vec![6])
            },
        ];
        for group in &mut seed {
            group
                .rooms
                .retain(|id| rooms.iter().any(|r| r.account == 0 && r.remote_id == *id));
        }
        groups.apply_server(0, seed);
        groups
    }

    pub fn custom(&self, account: usize) -> &[ChatGroup] {
        self.accounts
            .get(&account)
            .map_or(&[], AccountGroups::custom)
    }

    pub fn selected(&self, account: usize) -> Filter {
        if self.disable_chat_group || self.hide_chat_group_sidebar {
            return Filter::All;
        }
        self.accounts
            .get(&account)
            .map_or(Filter::All, |s| s.selected)
    }

    pub fn select(&mut self, account: usize, filter: Filter) -> bool {
        if self.disable_chat_group
            || self.hide_chat_group_sidebar
            || matches!(filter, Filter::Custom(i) if i >= self.custom(account).len())
        {
            return false;
        }
        self.accounts.entry(account).or_default().selected = filter;
        true
    }

    fn matches(&self, account: usize, filter: Filter, room: &Room) -> bool {
        room.account == account
            && match filter {
                Filter::All => true,
                Filter::Group => room.group,
                Filter::Private => !room.group,
                Filter::Custom(i) => self.custom(account).get(i).is_some_and(|group| {
                    (group.include_all_personal && !room.group)
                        || group.rooms.contains(&room.remote_id)
                }),
            }
    }

    pub fn visible(
        &self,
        account: usize,
        rooms: &[Room],
        query: &str,
        unread_only: bool,
    ) -> Vec<usize> {
        let query = query.trim().to_uppercase();
        let filter = self.selected(account);
        let mut visible: Vec<_> = rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                (!unread_only || r.unread > 0)
                    && self.matches(account, filter, r)
                    && (query.is_empty()
                        || r.name.to_uppercase().contains(&query)
                        || r.remote_id.to_string().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        // Bridge 和演示数据已有活跃顺序，同级保持原有次序。
        visible.sort_by_key(|&i| (!rooms[i].pinned, std::cmp::Reverse(rooms[i].activity_ms)));
        visible
    }

    pub fn unread(&self, account: usize, rooms: &[Room], filter: Filter) -> usize {
        if self.disable_chat_group_dot {
            return 0;
        }
        rooms
            .iter()
            .filter(|r| {
                !r.hidden
                    && r.unread > 0
                    && (r.priority >= self.notify_level || r.at_me || (r.at_all && !self.mute_all))
                    && self.matches(account, filter, r)
            })
            .fold(0usize, |total, r| {
                total.saturating_add(if self.count_messages { r.unread } else { 1 })
            })
    }

    pub fn revision(&self, account: usize) -> u64 {
        self.accounts.get(&account).map_or(0, |s| s.revision)
    }

    fn changed(&mut self, account: usize) -> &mut AccountGroups {
        // 移除账号后即使复用槽位，旧编辑草稿也不能覆盖新身份。
        self.generation += 1;
        let state = self.accounts.entry(account).or_default();
        state.revision = self.generation;
        state
    }

    pub fn apply_server(&mut self, account: usize, groups: Vec<ChatGroup>) {
        let state = self.accounts.entry(account).or_default();
        if state.local.is_some() {
            state.server = groups;
            return;
        }
        self.changed(account).refresh(|s| s.server = groups);
    }

    pub fn remove_account(&mut self, account: usize) {
        self.accounts.remove(&account);
    }

    pub fn has_override(&self, account: usize) -> bool {
        self.accounts
            .get(&account)
            .is_some_and(|s| s.local.is_some())
    }

    pub fn save(
        &mut self,
        account: usize,
        groups: ChatGroups,
        selected: Filter,
    ) -> Result<(), String> {
        if matches!(selected, Filter::Custom(i) if i >= groups.groups.len()) {
            return Err("分组已变更，请重新选择".into());
        }
        self.accounts
            .entry(account)
            .or_default()
            .store
            .save(&groups)?;
        let state = self.changed(account);
        state.local = Some(groups);
        state.selected = selected;
        Ok(())
    }

    pub fn toggle(&mut self, account: usize, index: usize, remote_id: i64) -> Result<(), String> {
        let mut groups = ChatGroups {
            groups: self.custom(account).to_vec(),
        };
        if index >= groups.groups.len() {
            return Err("分组已不存在".into());
        }
        groups.toggle_room_in_group(index, remote_id);
        self.save(account, groups, self.selected(account))
    }

    pub fn restore(&mut self, account: usize) -> Result<(), String> {
        if self.has_override(account) {
            self.accounts[&account].store.clear()?;
            self.changed(account).refresh(|s| s.local = None);
        }
        Ok(())
    }
}
