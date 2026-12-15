//! 群成员数缓存与按需加载。
//!
//! 成员数按「账号 + 协议房间号」归属，每个账号至多自动请求一次群资料；
//! 失败只保留通用群聊文案，不阻塞聊天，也不向状态栏或 toast 报错。

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use crate::app::i18n::Text;
use crate::ica::{IcaCommand, types::contact::GroupContact};
use crate::model::{Chat, Room};

#[derive(Default)]
pub struct GroupInfo {
    counts: HashMap<(usize, i64), usize>,
    loads: HashMap<usize, Load>,
}

#[derive(Clone, Copy)]
enum Load {
    Pending(u64),
    Done,
    Failed,
}

impl GroupInfo {
    pub fn reset(&mut self, account: usize) {
        self.counts.retain(|(owner, _), _| *owner != account);
        self.loads.remove(&account);
    }

    pub fn count(&self, account: usize, remote: i64) -> Option<usize> {
        self.counts
            .get(&(account, remote))
            .copied()
            .filter(|&count| count > 0)
    }

    /// 只更新对应账号的群房间。缺失或无效成员数视为未知，不覆盖仍有效的缓存。
    pub fn apply(&mut self, account: usize, rows: impl IntoIterator<Item = (i64, Option<usize>)>) {
        for (remote, count) in rows {
            if remote < 0
                && let Some(count) = count.filter(|&count| count > 0)
            {
                self.counts.insert((account, remote), count);
            }
        }
    }

    /// 收到带请求号的群资料回执；晚到的旧回执或非在途请求一律忽略。
    pub fn receive(&mut self, account: usize, name: &str, data: &Value) {
        let Some(Load::Pending(expected)) = self.loads.get(&account).copied() else {
            return;
        };
        if data["requestId"].as_u64() != Some(expected) {
            return;
        }
        let next = if name == "groupInfoResponse" {
            match parse_counts(data["items"].as_array()) {
                Some(rows) => {
                    self.apply(account, rows);
                    Load::Done
                }
                None => Load::Failed,
            }
        } else {
            Load::Failed
        };
        self.loads.insert(account, next);
    }
}

fn parse_counts(items: Option<&Vec<Value>>) -> Option<Vec<(i64, Option<usize>)>> {
    let items = items?;
    let mut valid = 0usize;
    let mut rows = Vec::with_capacity(items.len());
    for item in items {
        let Ok(group) = GroupContact::deserialize(item) else {
            continue;
        };
        if group.group_id <= 0 {
            continue;
        }
        valid += 1;
        let count = group
            .member_count
            .and_then(|count| usize::try_from(count).ok())
            .filter(|&count| count > 0);
        rows.push((group.room_id(), count));
    }
    if !items.is_empty() && valid == 0 {
        return None;
    }
    Some(rows)
}

/// 主窗或独立窗口渲染群聊时调用：有已知成员数、请求在途或已结算的账号都不再发命令。
pub fn ensure(chat: &mut Chat, index: usize) {
    if !chat.is_live() {
        return;
    }
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    if !room.group || room.remote_id >= 0 {
        return;
    }
    let (account, remote) = (room.account, room.remote_id);
    if chat.directory.group_info.count(account, remote).is_some()
        || chat.directory.group_info.loads.contains_key(&account)
    {
        return;
    }
    let Some(bridge) = chat.bridge.as_ref() else {
        return;
    };
    if !bridge.can_dispatch(room) {
        return;
    }
    let request_id = chat.directory.request();
    if chat
        .dispatch_account(account, IcaCommand::FetchGroupInfo { request_id })
        .is_ok()
    {
        chat.directory
            .group_info
            .loads
            .insert(account, Load::Pending(request_id));
    }
}

/// 头部副标题：群聊优先显示真实成员数，未知回退通用群聊；好友固定显示好友。
pub fn subtitle(chat: &Chat, room: &Room, tr: &Text) -> String {
    if !room.group {
        return tr.room_friend.to_owned();
    }
    match chat
        .directory
        .group_info
        .count(room.account, room.remote_id)
    {
        Some(count) => tr.member_count(count),
        None => tr.room_group.to_owned(),
    }
}
