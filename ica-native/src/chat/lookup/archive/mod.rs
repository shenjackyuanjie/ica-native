//! 会话、全局和发言人检索复用同一套查询快照、分页与显隐规则。

mod hit;
mod page;
mod query;
mod sender;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::bridge::patch::Renewal;
use crate::chat::lookup::{Tab, seek};
use crate::ica::{BridgeEvent, BridgeEventKind};
use crate::model::{Chat, Redaction, Visibility};
pub use hit::{Hit, format_time};
use hit::{matches_keyword, summary};
use query::state;
pub use query::{Archive, RoomFilter, request};
pub use sender::{SenderFilter, SenderScope, known_senders};

const TABS: [Tab; 3] = [Tab::Room, Tab::Global, Tab::Sender];

/// 点击任意检索结果跳转到目标会话并定位原文。
pub fn jump_to_hit(chat: &mut Chat, hit: &Hit, detached: bool) -> Option<usize> {
    let target_index = if let Some(idx) = chat.rooms.iter().position(|r| {
        r.account == hit.account
            && (hit.room_id == 0 || r.id == hit.room_id)
            && r.remote_id == hit.remote_room_id
    }) {
        idx
    } else {
        chat.open_room(hit.account, hit.remote_room_id, hit.room_name.clone())
            .ok()?
    };
    if !detached && chat.main_room_index() != Some(target_index) {
        chat.select(target_index);
    }
    seek::start(chat, target_index, hit.target.clone());
    Some(target_index)
}

pub fn check_timeouts(chat: &mut Chat, index: usize) -> Option<Duration> {
    let lookup = &mut chat.rooms[index].lookup;
    TABS.into_iter()
        .filter_map(|tab| {
            let search = state(lookup, tab);
            let wait = search
                .waiting
                .as_ref()?
                .deadline
                .checked_duration_since(Instant::now());
            if wait.is_none() {
                search.fail("等待搜索结果超时，请重试");
            }
            wait
        })
        .min()
}

pub fn account_matches(chat: &Chat, room_account: usize, uin: i64, event: &BridgeEvent) -> bool {
    if let Ok(parsed) = event.bridge_key.parse::<usize>() {
        return room_account == parsed;
    }
    chat.account_uid(room_account) == Some(uin)
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let data = event.payload().get(0).unwrap_or(event.payload());
    let (legacy_sender, failed) = match &event.kind {
        BridgeEventKind::SearchMessagesResponse(_) => (false, false),
        BridgeEventKind::MemberHistoryResponse(_) => (true, false),
        BridgeEventKind::CommandFailed(_) => match data["kind"].as_str() {
            Some("searchMessages") => (false, true),
            Some("fetchMessagesBySender") => (true, true),
            _ => return,
        },
        _ => return,
    };
    let Some(id) = data["requestId"].as_u64() else {
        return;
    };
    for index in 0..chat.rooms.len() {
        let account = chat.rooms[index].account;
        if !account_matches(chat, account, uin, event) {
            continue;
        }
        for tab in TABS {
            let current = state(&mut chat.rooms[index].lookup, tab);
            if current
                .waiting
                .as_ref()
                .is_some_and(|w| w.id == id && w.legacy_sender == legacy_sender)
            {
                let mut search = std::mem::take(current);
                search.apply_response(chat, index, data, failed);
                *state(&mut chat.rooms[index].lookup, tab) = search;
                return;
            }
        }
    }
}

/// 入口统一消费已按账号解析的事件，房间为空表示旧协议账号级消息 ID。
pub fn on_removed(chat: &mut Chat, account: usize, remote_room: Option<i64>, ids: &[String]) {
    let ids: HashSet<_> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() {
        return;
    }
    for room in chat.rooms.iter_mut().filter(|r| r.account == account) {
        for tab in TABS {
            let search = state(&mut room.lookup, tab);
            let Some(query) = &mut search.query else {
                continue;
            };
            if query.room.is_some() && remote_room.is_some() && query.room != remote_room {
                continue;
            }
            for id in &ids {
                query.redacted.remember(remote_room, id, Redaction::Hidden);
            }
            search.results.retain(|hit| {
                let removed = remote_room.is_none_or(|remote| hit.remote_room_id == remote)
                    && ids.contains(hit.remote_msg_id.as_str());
                if removed {
                    query
                        .seen
                        .remove(&(hit.remote_room_id, hit.remote_msg_id.clone()));
                }
                !removed
            });
        }
    }
}

/// 只从已恢复的本地消息重建摘要；未加载的原文等待下次搜索回包，不缓存被遮蔽的正文。
pub fn on_revealed(chat: &mut Chat, account: usize, remote_room: Option<i64>, id: &str) {
    if id.is_empty() {
        return;
    }
    // 先定位一次待恢复的本地行，不为每个已打开的全局检索重新扫描全部聊天记录。
    let restored: Vec<_> = chat
        .rooms
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            r.account == account && remote_room.is_none_or(|remote| remote == r.remote_id)
        })
        .filter_map(|(index, room)| {
            Some((
                index,
                room.messages.iter().position(|msg| msg.remote_id == id)?,
            ))
        })
        .collect();
    for index in 0..chat.rooms.len() {
        if chat.rooms[index].account != account {
            continue;
        }
        for tab in TABS {
            let current = state(&mut chat.rooms[index].lookup, tab);
            let Some(mut query) = current.query.take() else {
                continue;
            };
            if remote_room.is_none() || query.room.is_none() || query.room == remote_room {
                query
                    .redacted
                    .update(remote_room, id, Visibility::default(), Some(true), None);
                for &(ri, mi) in &restored {
                    let room = &chat.rooms[ri];
                    if query.room.is_none_or(|remote| remote == room.remote_id)
                        && query.room_filter.accepts(room.group)
                        && let Some(hit) = query.local_hit(chat, room, &room.messages[mi])
                    {
                        let search = state(&mut chat.rooms[index].lookup, tab);
                        search.results.push(hit);
                        search.sort();
                    }
                }
            }
            state(&mut chat.rooms[index].lookup, tab).query = Some(query);
        }
    }
}

/// 只使用桥接层已解析好的补丁，不再从原始事件二次解析。
pub fn on_renewal(chat: &mut Chat, renewal: &Renewal) {
    let id = &renewal.message_id;
    let patch = &renewal.patch;
    if id.is_empty() {
        return;
    }
    let blocked = renewal.room_id.is_some_and(|remote| {
        chat.bridge
            .as_ref()
            .and_then(|b| b.redactions(renewal.account))
            .is_some_and(|redactions| redactions.reason(remote, id).is_some())
    });
    if blocked || patch.redaction_reason().is_some() {
        on_removed(
            chat,
            renewal.account,
            renewal.room_id,
            std::slice::from_ref(id),
        );
        return;
    }
    if patch.reveal == Some(true) {
        super::on_revealed(chat, renewal.account, renewal.room_id, id);
    }
    let Some(content) = patch.content.as_deref() else {
        return;
    };
    let file = patch
        .files
        .as_ref()
        .and_then(|files| files.first()?.name.as_deref());
    for room in chat
        .rooms
        .iter_mut()
        .filter(|r| r.account == renewal.account)
    {
        for tab in TABS {
            let search = state(&mut room.lookup, tab);
            let Some(query) = &mut search.query else {
                continue;
            };
            search.results.retain_mut(|hit| {
                if hit.remote_msg_id != *id
                    || renewal.room_id.is_some_and(|r| r != hit.remote_room_id)
                {
                    return true;
                }
                if !matches_keyword(&query.needle, content, file) {
                    query.seen.remove(&(hit.remote_room_id, id.clone()));
                    return false;
                }
                hit.summary = summary(content, file, &query.keyword);
                true
            });
        }
    }
}
