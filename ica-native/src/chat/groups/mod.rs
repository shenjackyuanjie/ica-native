//! 侧栏和会话列表共用的分组规则。账号内用协议房间号，列表返回全局 UI 下标。

mod storage;
#[cfg(test)]
#[path = "tests/groups.rs"]
mod tests;

use crate::chat_groups::{ChatGroup, ChatGroups};
use crate::model::Room;
use crate::preferences::Reading;
use std::borrow::Cow;
use std::collections::HashMap;
use storage::Store;

/// 只去旧版群名里的 <$%& + 1-4 个 U+0000..U+01FF + > 表情代码。
/// 真实 emoji、普通文字与源数据保持不动，显示层裁剪不影响检索与协议字段。
pub fn clean_group_name(name: &str) -> Cow<'_, str> {
    if !name.contains('<') {
        return Cow::Borrowed(name);
    }
    let mut cleaned = String::with_capacity(name.len());
    let mut index = 0;
    while index < name.len() {
        if name.as_bytes()[index] == b'<'
            && let Some(end) = legacy_emote_end(name, index)
        {
            index = end;
            continue;
        }
        let ch = name[index..].chars().next().expect("索引落在字符边界");
        cleaned.push(ch);
        index += ch.len_utf8();
    }
    if cleaned.len() == name.len() {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(cleaned)
    }
}

/// 与 Electron `removeGroupNameEmotes` 的 `/<[$%&][\u0000-\u01ff]{1,4}>/g` 等价。
fn legacy_emote_end(name: &str, start: usize) -> Option<usize> {
    let mut chars = name[start + 1..].char_indices();
    match chars.next() {
        Some((_, '$' | '%' | '&')) => {}
        _ => return None,
    }
    let mut count = 0;
    for (offset, ch) in chars {
        if ch == '>' {
            return (1..=4).contains(&count).then_some(start + offset + 2);
        }
        if u32::from(ch) > 0x01FF {
            return None;
        }
        count += 1;
        if count > 4 {
            return None;
        }
    }
    None
}

/// 列表、窗口标题与右键菜单共用的显示名；原名仍保留在 Room 上。
/// 只处理群名，私聊昵称可能恰好含尖括号，不能当旧表情代码裁剪；裁空时回退原名。
pub fn room_name(room: &Room, clean: bool) -> Cow<'_, str> {
    if !clean || !room.group {
        return Cow::Borrowed(&room.name);
    }
    match clean_group_name(&room.name) {
        Cow::Borrowed(name) => Cow::Borrowed(name),
        Cow::Owned(name) if name.is_empty() => Cow::Borrowed(&room.name),
        Cow::Owned(name) => Cow::Owned(name),
    }
}

/// 分组徽标与会话列表共用的计数规则：普通消息必须达到通知优先级，
/// @我 与未被静音统计的 @全体 在分组计数里保留例外；免打扰硬限制只作用于提醒。
pub fn counts_unread(room: &Room, reading: Reading) -> bool {
    !room.hidden
        && room.unread > 0
        && (room.priority >= reading.notify_level
            || room.at_me
            || (room.at_all && !reading.mute_all))
}

/// 检索匹配显示名或原名，清理群名后仍可用原始表情代码命中；私聊只按原名匹配。
pub fn matches_query(room: &Room, query: &str, clean: bool) -> bool {
    query.is_empty()
        || room.name.to_uppercase().contains(query)
        || room.remote_id.to_string().contains(query)
        || (clean && room.group && room_name(room, true).to_uppercase().contains(query))
}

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

#[derive(Default)]
pub struct Groups {
    accounts: HashMap<usize, AccountGroups>,
    generation: u64,
    #[cfg(test)]
    test_state_dir: Option<std::path::PathBuf>,
    pub disable_chat_group: bool,
    pub disable_chat_group_dot: bool,
    pub count_messages: bool,
    pub hide_chat_group_sidebar: bool,
}

impl Groups {
    /// 测试入口：用项目内临时目录预存快捷会话并绑定账号文件键，验证真实落盘读写。
    #[cfg(test)]
    pub fn bind_shortcuts_for_test(
        &mut self,
        account: usize,
        key: &str,
        dir: &std::path::Path,
        shortcuts: &[(String, i64)],
    ) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join(storage::SHORTCUTS_FILE),
            serde_json::to_vec(shortcuts).unwrap(),
        )
        .unwrap();
        self.accounts.entry(account).or_default().store =
            storage::Store::File(std::path::PathBuf::from(key));
        self.test_state_dir = Some(dir.to_path_buf());
    }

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
        reading: Reading,
    ) -> Vec<usize> {
        let query = query.trim().to_uppercase();
        let filter = self.selected(account);
        let clean = reading.clean_group_names;
        let mut visible: Vec<_> = rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                (!unread_only || r.unread > 0)
                    && self.matches(account, filter, r)
                    && matches_query(r, &query, clean)
            })
            .map(|(i, _)| i)
            .collect();
        // 置顶始终在最前且仍按时间；只有非置顶组在开启后按通知级别排序。
        visible.sort_by_key(|&i| {
            let room = &rooms[i];
            let priority = if reading.sort_priority && !room.pinned {
                room.priority
            } else {
                0
            };
            (
                !room.pinned,
                std::cmp::Reverse(priority),
                std::cmp::Reverse(room.activity_ms),
            )
        });
        visible
    }

    pub fn unread(
        &self,
        account: usize,
        rooms: &[Room],
        filter: Filter,
        reading: Reading,
    ) -> usize {
        if self.disable_chat_group_dot {
            return 0;
        }
        rooms
            .iter()
            .filter(|r| counts_unread(r, reading) && self.matches(account, filter, r))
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
