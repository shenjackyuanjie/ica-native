//! 服务端分页只看原始页。命中去重、日期和可见性过滤均在推进游标之后。

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use super::hit::{Hit, summary};
use super::query::{Archive, RoomFilter};
use crate::chat::lookup::{next_request_id, seek::Target};
use crate::ica::{IcaCommand, SearchCursor, SearchRequest, types::message::Message as WireMessage};
use crate::model::{Chat, Visibility};

const PAGE_SIZE: usize = 20;
// Bridge 只返回混合页。每次操作最多自动多查 9 页，避免稀少的会话类型触发无界扫描。
const MAX_AUTO_SKIPS: usize = 9;
const TIMEOUT: Duration = Duration::from_secs(21);

pub struct Pending {
    pub id: u64,
    pub deadline: Instant,
    pub legacy_sender: bool,
}

#[derive(Default)]
pub struct Page {
    offset: usize,
    auto_skips: usize,
    cursor: Option<SearchCursor>,
    // 即使旧桥忽略 offset 并重复整页，也不会无限请求。
    ends: HashSet<SearchCursor>,
}

fn room_id(row: &Value) -> Option<i64> {
    let id = row.get("roomId")?;
    id.as_i64()
        .or_else(|| id.as_str()?.parse().ok())
        .filter(|&v| v != 0)
}

impl Page {
    fn advance(&mut self, room: Option<i64>, rows: &[Value]) -> bool {
        self.offset += rows.len();
        if rows.len() < PAGE_SIZE {
            return false;
        }
        let last = &rows[rows.len() - 1];
        // 原版以最后一条的协议时间和 ID 定位；无时间时不能用反序列化补出的当前时间。
        let end = SearchCursor {
            room_id: room.or_else(|| room_id(last)).unwrap_or_default(),
            time: last["time"]
                .as_i64()
                .or_else(|| last["time"].as_str()?.parse().ok())
                .unwrap_or_default(),
            id: last["_id"].clone(),
        };
        if !self.ends.insert(end.clone()) {
            return false;
        }
        self.cursor =
            (end.time != 0 && end.room_id != 0 && (end.id.is_string() || end.id.is_number()))
                .then_some(end);
        true
    }
}

impl Archive {
    pub fn dispatch(&mut self, chat: &Chat, index: usize) {
        let (Some(query), Some(bridge)) = (&self.query, &chat.bridge) else {
            return;
        };
        if query.room == Some(0) {
            self.fail("目标会话不可用");
            return;
        }
        if !query.name.is_empty() && query.sender_id.is_none() {
            return;
        }
        if bridge.generation(query.account) != query.generation {
            self.more = false;
            self.fail("连接已更换，请重新检索");
            return;
        }
        let request_id = next_request_id();
        let offset = query.page.offset;
        let cursor = bridge.capabilities(query.account).search_cursor;
        let (start_time, end_time) = query.dates.bounds();
        // 仅旧桥的本会话纯发言记录沿用专用接口。该接口的 0 只覆盖群聊。
        let cmd = if let (Some(room_id), Some(sender_id)) = (query.room, query.sender_id)
            && !cursor
            && query.keyword.is_empty()
            && query.dates.is_unbounded()
        {
            IcaCommand::FetchMessagesBySender {
                request_id,
                room_id,
                sender_id,
                offset,
                snapshot_time: query.snapshot,
            }
        } else {
            IcaCommand::SearchMessages(SearchRequest {
                request_id,
                room_id: query.room.unwrap_or_default(),
                keyword: query.keyword.clone(),
                offset,
                cursor: if cursor {
                    query.page.cursor.clone()
                } else {
                    None
                },
                sender_id: query.sender_id,
                start_time,
                end_time,
            })
        };
        let legacy_sender = matches!(cmd, IcaCommand::FetchMessagesBySender { .. });
        let sent = if query.room.is_some() {
            chat.dispatch(index, |_| cmd)
        } else {
            chat.dispatch_account(query.account, cmd)
        };
        match sent {
            Ok(()) => {
                self.waiting = Some(Pending {
                    id: request_id,
                    deadline: Instant::now() + TIMEOUT,
                    legacy_sender,
                });
            }
            Err(err) => self.fail(err),
        }
    }

    pub fn apply_response(&mut self, chat: &Chat, index: usize, data: &Value, failed: bool) {
        let (Some(query), Some(req)) = (&mut self.query, &self.waiting) else {
            return;
        };
        if data["roomId"].as_i64() != Some(query.room.unwrap_or_default())
            || chat
                .bridge
                .as_ref()
                .is_none_or(|b| b.generation(query.account) != query.generation)
        {
            return;
        }
        if req.deadline <= Instant::now() {
            self.fail("等待搜索结果超时，请重试");
            return;
        }
        if failed {
            self.fail(
                data["message"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("服务端查询失败，请重试"),
            );
            return;
        }
        if data["offset"].as_u64() != Some(query.page.offset as u64)
            || data["senderId"].as_i64() != query.sender_id
            || (!req.legacy_sender && data["keyword"].as_str() != Some(&query.keyword))
        {
            return;
        }
        let Some(rows) = data["messages"].as_array() else {
            self.fail("搜索响应格式无效，请重试");
            return;
        };
        self.waiting = None;
        self.more = query.page.advance(query.room, rows);
        let mut has_matching_room = false;
        for row in rows {
            let remote = room_id(row);
            if remote.is_some() && query.room.is_some() && remote != query.room {
                continue;
            }
            // 全局结果必须自带房间号，不能把未知来源的消息归给发起查询的房间。
            let Some(remote) = query.room.or(remote) else {
                continue;
            };
            if !query.room_filter.accepts(remote < 0) {
                continue;
            }
            has_matching_room = true;
            let Ok(msg) = WireMessage::deserialize(row) else {
                continue;
            };
            if msg.msg_id.is_empty() {
                continue;
            }
            let room = chat
                .rooms
                .iter()
                .find(|r| r.account == query.account && r.remote_id == remote);
            if Visibility::from_wire(&msg).redaction().is_some()
                || query.blocked(chat, remote, &msg.msg_id)
                || room.is_some_and(|r| {
                    r.messages.iter().any(|m| {
                        m.remote_id == msg.msg_id
                            && (m.system || m.hidden || m.visibility.redaction().is_some())
                    })
                })
            {
                query
                    .redacted
                    .remember(Some(remote), &msg.msg_id, crate::model::Redaction::Hidden);
                if query.seen.remove(&(remote, msg.msg_id.clone())) {
                    self.results.retain(|hit| {
                        hit.remote_room_id != remote || hit.remote_msg_id != msg.msg_id
                    });
                }
                continue;
            }
            let time = msg.time.timestamp_millis();
            if msg.system
                || !query.dates.accepts(time)
                || query.sender_id.is_some_and(|id| id != msg.sender_id)
                || !query.seen.insert((remote, msg.msg_id.clone()))
            {
                continue;
            }
            self.results.push(Hit {
                account: query.account,
                room_id: room.map_or(0, |r| r.id),
                remote_room_id: remote,
                room_name: room.map_or_else(
                    || {
                        if remote < 0 {
                            format!("群聊 {}", remote.unsigned_abs())
                        } else {
                            format!("私聊 {remote}")
                        }
                    },
                    |r| r.name.clone(),
                ),
                target: Target::Remote(msg.msg_id.clone()),
                remote_msg_id: msg.msg_id,
                author: msg.sender_name,
                sender_id: msg.sender_id,
                time,
                summary: summary(
                    &msg.content,
                    msg.files.first().and_then(|f| f.name.as_deref()),
                    &query.keyword,
                ),
            });
        }
        if self.more
            && query.room_filter != RoomFilter::All
            && !has_matching_room
            && query.page.auto_skips < MAX_AUTO_SKIPS
        {
            query.page.auto_skips += 1;
            self.dispatch(chat, index);
            return;
        }
        query.page.auto_skips = 0;
        self.sort();
    }
}
