//! 历史漫游拉取(C02)与批量拉取近期会话历史(C03)。

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::chat::lookup::archive::account_matches;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Room};

const ROAM_TIMEOUT: Duration = Duration::from_secs(30);
const BATCH_ROOM_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub enum RoamStatus {
    #[default]
    Idle,
    Fetching {
        initial_count: usize,
        fetched_count: usize,
        notice: String,
    },
    Done {
        fetched_count: usize,
    },
    Stopped {
        fetched_count: usize,
    },
    Failed(String),
}

/// C02：当前会话漫游历史拉取状态。
#[derive(Default)]
pub struct RoamState {
    pub status: RoamStatus,
    pub deadline: Option<Instant>,
}

impl RoamState {
    pub fn fetching(&self) -> bool {
        matches!(self.status, RoamStatus::Fetching { .. })
    }

    pub fn status_text(&self) -> String {
        match &self.status {
            RoamStatus::Idle => "尚未发起漫游拉取".into(),
            RoamStatus::Fetching {
                fetched_count,
                notice,
                ..
            } => {
                if notice.is_empty() {
                    format!("正在拉取漫游历史… 已获取 {fetched_count} 条")
                } else {
                    format!("{notice}（已获取 {fetched_count} 条）")
                }
            }
            RoamStatus::Done { fetched_count } => {
                format!("漫游历史拉取完成，共获取 {fetched_count} 条")
            }
            RoamStatus::Stopped { fetched_count } => {
                format!("已停止拉取，停止前获取 {fetched_count} 条")
            }
            RoamStatus::Failed(err) => format!("拉取失败：{err}"),
        }
    }
}

/// C02：主动拉取当前会话漫游历史。
pub fn start_single(chat: &mut Chat, index: usize) {
    let demo = chat.is_demo();
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    if room.lookup.roam.fetching() {
        return;
    }
    let initial_count = room.messages.len();
    if demo {
        if room.has_older {
            crate::app::demo::load_older(room);
        }
        let fetched_count = room.messages.len().saturating_sub(initial_count);
        room.lookup.roam.status = RoamStatus::Done { fetched_count };
        room.lookup.roam.deadline = None;
        return;
    }
    let remote_id = room.remote_id;
    let cmd = IcaCommand::FetchLatestHistory {
        room_id: remote_id,
        current_loaded_messages: initial_count,
    };
    room.lookup.roam.status = RoamStatus::Fetching {
        initial_count,
        fetched_count: 0,
        notice: "正在向服务端请求漫游历史…".into(),
    };
    room.lookup.roam.deadline = Some(Instant::now() + ROAM_TIMEOUT);
    if let Err(err) = chat.dispatch(index, |_| cmd) {
        chat.rooms[index].lookup.roam.status = RoamStatus::Failed(err.into());
        chat.rooms[index].lookup.roam.deadline = None;
    }
}

/// C02：停止拉取当前会话漫游历史。
pub fn stop_single(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let account = room.account;
    let fetched = match &room.lookup.roam.status {
        RoamStatus::Fetching { fetched_count, .. } => *fetched_count,
        _ => 0,
    };
    if chat.bridge.is_some() {
        let _ = chat.dispatch_account(account, IcaCommand::StopFetchingHistory);
    }
    let roam = &mut chat.rooms[index].lookup.roam;
    roam.status = RoamStatus::Stopped {
        fetched_count: fetched,
    };
    roam.deadline = None;
}

#[derive(Clone)]
pub struct BatchItem {
    pub account: usize,
    pub room_id: i64,
    pub remote_id: i64,
    pub name: String,
    pub before_count: usize,
}

#[derive(Clone)]
pub struct BatchOutcome {
    pub room_name: String,
    pub fetched: usize,
    pub error: Option<String>,
}

/// C03：批量拉取近期会话历史状态。
pub struct BatchState {
    pub recent_limit: usize,
    pub limit_input: String,
    pub selected: HashSet<i64>,
    pub initialized: bool,
    pub running: bool,
    pub stopped: bool,
    pub total: usize,
    pub queue: VecDeque<BatchItem>,
    pub current: Option<BatchItem>,
    pub current_deadline: Option<Instant>,
    pub outcomes: Vec<BatchOutcome>,
    pub notice: Option<String>,
}

impl Default for BatchState {
    fn default() -> Self {
        Self {
            recent_limit: 5,
            limit_input: "5".into(),
            selected: HashSet::new(),
            initialized: false,
            running: false,
            stopped: false,
            total: 0,
            queue: VecDeque::new(),
            current: None,
            current_deadline: None,
            outcomes: Vec::new(),
            notice: None,
        }
    }
}

impl BatchState {
    pub fn completed_count(&self) -> usize {
        self.outcomes.len()
    }

    pub fn total_fetched(&self) -> usize {
        self.outcomes.iter().map(|o| o.fetched).sum()
    }
}

/// 按活跃时间倒序列出可批量拉取的近期会话下标。
pub fn recent_room_indices(chat: &Chat, host_account: usize) -> Vec<usize> {
    let demo = chat.is_demo();
    let mut list: Vec<(usize, i64)> = chat
        .rooms
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            (demo || r.account == host_account) && !r.hidden && !(r.id == 0 && r.name.is_empty())
        })
        .map(|(i, r)| (i, r.activity_ms))
        .collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.into_iter().map(|(i, _)| i).collect()
}

/// 按最近 N 个会话初始化或重置勾选集合。
pub fn select_recent(chat: &mut Chat, index: usize, limit: usize) {
    let limit = limit.clamp(1, 50);
    let Some(host_account) = chat.rooms.get(index).map(|r| r.account) else {
        return;
    };
    let picked: HashSet<i64> = recent_room_indices(chat, host_account)
        .into_iter()
        .take(limit)
        .map(|i| chat.rooms[i].id)
        .collect();
    let b = &mut chat.rooms[index].lookup.batch;
    b.recent_limit = limit;
    b.limit_input = limit.to_string();
    b.selected = picked;
    b.initialized = true;
}

/// C03：启动批量拉取近期会话历史。
pub fn start_batch(chat: &mut Chat, index: usize) {
    let Some(host_account) = chat.rooms.get(index).map(|r| r.account) else {
        return;
    };
    if chat.rooms[index].lookup.batch.running {
        return;
    }
    if chat.rooms[index].lookup.batch.selected.is_empty() {
        let limit = chat.rooms[index].lookup.batch.recent_limit.max(1);
        select_recent(chat, index, limit);
    }
    let selected = chat.rooms[index].lookup.batch.selected.clone();
    let ordered = recent_room_indices(chat, host_account);
    let mut queue = VecDeque::new();
    for ri in ordered {
        let room = &chat.rooms[ri];
        if selected.contains(&room.id) {
            queue.push_back(BatchItem {
                account: room.account,
                room_id: room.id,
                remote_id: room.remote_id,
                name: room.name.clone(),
                before_count: room.messages.len(),
            });
        }
    }
    let b = &mut chat.rooms[index].lookup.batch;
    if queue.is_empty() {
        b.notice = Some("请先勾选至少一个会话".into());
        return;
    }
    b.total = queue.len();
    b.queue = queue;
    b.current = None;
    b.current_deadline = None;
    b.outcomes.clear();
    b.running = true;
    b.stopped = false;
    b.notice = None;
    dispatch_next_batch(chat, index);
}

/// C03：中途停止批量拉取并通知服务端中止。
pub fn stop_batch(chat: &mut Chat, index: usize) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let active_account = room
        .lookup
        .batch
        .current
        .as_ref()
        .map_or(room.account, |item| item.account);
    if chat.bridge.is_some() && room.lookup.batch.running {
        let _ = chat.dispatch_account(active_account, IcaCommand::StopFetchingHistory);
    }
    let b = &mut chat.rooms[index].lookup.batch;
    b.queue.clear();
    b.current = None;
    b.current_deadline = None;
    b.running = false;
    b.stopped = true;
    b.notice = Some("已中途停止批量拉取".into());
}

/// 推进批量拉取队列（演示模式每次推进一步，在线模式等待事件回流推进）。
pub fn dispatch_next_batch(chat: &mut Chat, host_index: usize) {
    let demo = chat.is_demo();
    loop {
        let Some(next) = chat.rooms[host_index].lookup.batch.queue.pop_front() else {
            let b = &mut chat.rooms[host_index].lookup.batch;
            b.running = false;
            b.current = None;
            b.current_deadline = None;
            b.notice = Some(format!(
                "批量拉取完成：{} / {} 个会话，共获取 {} 条",
                b.completed_count(),
                b.total,
                b.total_fetched()
            ));
            return;
        };
        let Some(target_idx) = chat.rooms.iter().position(|r| r.id == next.room_id) else {
            chat.rooms[host_index]
                .lookup
                .batch
                .outcomes
                .push(BatchOutcome {
                    room_name: next.name,
                    fetched: 0,
                    error: Some("会话已移除".into()),
                });
            continue;
        };
        let before = chat.rooms[target_idx].messages.len();
        if demo {
            let target = &mut chat.rooms[target_idx];
            if target.has_older {
                crate::app::demo::load_older(target);
            }
            let fetched = target.messages.len().saturating_sub(before);
            let b = &mut chat.rooms[host_index].lookup.batch;
            b.outcomes.push(BatchOutcome {
                room_name: next.name,
                fetched,
                error: None,
            });
            // 演示模式每帧推进一步，以便界面展示进度且支持中途停止。
            b.current = None;
            b.current_deadline = None;
            if b.queue.is_empty() {
                b.running = false;
                b.notice = Some(format!(
                    "批量拉取完成：{} / {} 个会话，共获取 {} 条",
                    b.completed_count(),
                    b.total,
                    b.total_fetched()
                ));
            }
            return;
        }
        let cmd = IcaCommand::FetchLatestHistory {
            room_id: next.remote_id,
            current_loaded_messages: before,
        };
        let item = BatchItem {
            before_count: before,
            ..next
        };
        match chat.dispatch(target_idx, |_| cmd) {
            Ok(()) => {
                let b = &mut chat.rooms[host_index].lookup.batch;
                b.notice = Some(format!("正在拉取 {} …", item.name));
                b.current = Some(item);
                b.current_deadline = Some(Instant::now() + BATCH_ROOM_TIMEOUT);
                return;
            }
            Err(err) => {
                chat.rooms[host_index]
                    .lookup
                    .batch
                    .outcomes
                    .push(BatchOutcome {
                        room_name: item.name,
                        fetched: 0,
                        error: Some(err.into()),
                    });
            }
        }
    }
}

/// 检查单会话与批量拉取的超时与演示步进。
pub fn tick(chat: &mut Chat, index: usize) -> Option<Duration> {
    let mut wait: Option<Duration> = None;
    if let Some(deadline) = chat.rooms[index].lookup.roam.deadline {
        if let Some(rem) = deadline.checked_duration_since(Instant::now()) {
            wait = Some(rem);
        } else {
            let fetched = match &chat.rooms[index].lookup.roam.status {
                RoamStatus::Fetching { fetched_count, .. } => *fetched_count,
                _ => 0,
            };
            chat.rooms[index].lookup.roam.status = if fetched > 0 {
                RoamStatus::Done {
                    fetched_count: fetched,
                }
            } else {
                RoamStatus::Failed("等待漫游历史响应超时".into())
            };
            chat.rooms[index].lookup.roam.deadline = None;
        }
    }
    if chat.rooms[index].lookup.batch.running {
        if chat.is_demo() {
            dispatch_next_batch(chat, index);
            if chat.rooms[index].lookup.batch.running {
                return Some(Duration::from_millis(16));
            }
        } else if let Some(deadline) = chat.rooms[index].lookup.batch.current_deadline {
            if let Some(rem) = deadline.checked_duration_since(Instant::now()) {
                wait = Some(wait.map_or(rem, |w| w.min(rem)));
            } else if let Some(cur) = chat.rooms[index].lookup.batch.current.take() {
                chat.rooms[index].lookup.batch.current_deadline = None;
                chat.rooms[index].lookup.batch.outcomes.push(BatchOutcome {
                    room_name: cur.name,
                    fetched: 0,
                    error: Some("拉取超时".into()),
                });
                dispatch_next_batch(chat, index);
            }
        }
    }
    wait
}

fn payload_message_count(data: &Value) -> usize {
    data.get("messages")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

fn extract_notice(data: &Value) -> Option<String> {
    if let Some(text) = data.as_str() {
        let t = text.trim();
        return (!t.is_empty()).then(|| t.to_owned());
    }
    for key in ["message", "text", "title", "content"] {
        if let Some(text) = data.get(key).and_then(Value::as_str) {
            let t = text.trim();
            if !t.is_empty() {
                return Some(t.to_owned());
            }
        }
    }
    None
}

fn room_loaded_count(rooms: &[Room], room_id: i64) -> usize {
    rooms
        .iter()
        .find(|r| r.id == room_id)
        .map_or(0, |r| r.messages.len())
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let name = event.name();
    if !matches!(
        name,
        "setMessages" | "appendOlderMessages" | "notifyMessage" | "closeLoading" | "commandFailed"
    ) {
        return;
    }
    let data = event.payload().get(0).unwrap_or(event.payload());
    // 本地首屏与单条恢复的 ACK 不是 Bridge 广播的漫游结果。
    if name == "setMessages"
        && (data["latestFetch"].as_bool() == Some(true) || data["compact"].as_bool() == Some(true))
    {
        return;
    }
    let remote_room = data.get("roomId").and_then(Value::as_i64);
    let mut advance_hosts = Vec::new();

    for index in 0..chat.rooms.len() {
        let room_account = chat.rooms[index].account;
        if !account_matches(chat, room_account, uin, event) {
            continue;
        }
        // 1) C02 单会话漫游拉取状态更新
        let cur_len = chat.rooms[index].messages.len();
        let remote_id = chat.rooms[index].remote_id;
        let roam = &mut chat.rooms[index].lookup.roam;
        if roam.fetching() {
            match name {
                "notifyMessage" => {
                    if let Some(text) = extract_notice(data)
                        && let RoamStatus::Fetching { notice, .. } = &mut roam.status
                    {
                        *notice = text;
                    }
                }
                "appendOlderMessages" if remote_room == Some(remote_id) => {
                    let incoming = payload_message_count(data);
                    if let RoamStatus::Fetching {
                        initial_count,
                        fetched_count,
                        ..
                    } = &mut roam.status
                    {
                        let delta = cur_len.saturating_sub(*initial_count);
                        *fetched_count = (*fetched_count + incoming).max(delta);
                        roam.deadline = Some(Instant::now() + ROAM_TIMEOUT);
                    }
                }
                "setMessages" if remote_room == Some(remote_id) => {
                    let incoming = payload_message_count(data);
                    let fetched = match &roam.status {
                        RoamStatus::Fetching {
                            initial_count,
                            fetched_count,
                            ..
                        } => {
                            let delta = cur_len.saturating_sub(*initial_count);
                            (*fetched_count).max(delta).max(incoming)
                        }
                        _ => incoming,
                    };
                    roam.status = RoamStatus::Done {
                        fetched_count: fetched,
                    };
                    roam.deadline = None;
                }
                "closeLoading" => {
                    let fetched = match &roam.status {
                        RoamStatus::Fetching {
                            initial_count,
                            fetched_count,
                            ..
                        } => (*fetched_count).max(cur_len.saturating_sub(*initial_count)),
                        _ => 0,
                    };
                    roam.status = RoamStatus::Done {
                        fetched_count: fetched,
                    };
                    roam.deadline = None;
                }
                "commandFailed" => {
                    let kind = data["kind"].as_str().unwrap_or_default();
                    if kind == "fetchHistory" && remote_room.is_none_or(|id| id == remote_id) {
                        let msg = data["message"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("服务端拒绝拉取漫游历史");
                        roam.status = RoamStatus::Failed(msg.into());
                        roam.deadline = None;
                    }
                }
                _ => {}
            }
        }

        // 2) C03 批量拉取状态更新
        if chat.rooms[index].lookup.batch.running {
            let matched = chat.rooms[index].lookup.batch.current.as_ref().map(|cur| {
                (
                    cur.room_id,
                    cur.remote_id,
                    cur.before_count,
                    cur.name.clone(),
                )
            });
            if let Some((cur_room_id, cur_remote_id, before_count, cur_name)) = matched {
                match name {
                    "notifyMessage" => {
                        if let Some(text) = extract_notice(data) {
                            chat.rooms[index].lookup.batch.notice =
                                Some(format!("{cur_name}：{text}"));
                        }
                    }
                    "setMessages" if remote_room == Some(cur_remote_id) => {
                        let now_count = room_loaded_count(&chat.rooms, cur_room_id);
                        let incoming = payload_message_count(data);
                        let fetched = now_count.saturating_sub(before_count).max(incoming);
                        let b = &mut chat.rooms[index].lookup.batch;
                        b.current = None;
                        b.current_deadline = None;
                        b.outcomes.push(BatchOutcome {
                            room_name: cur_name,
                            fetched,
                            error: None,
                        });
                        advance_hosts.push(index);
                    }
                    "closeLoading" => {
                        let now_count = room_loaded_count(&chat.rooms, cur_room_id);
                        let fetched = now_count.saturating_sub(before_count);
                        let b = &mut chat.rooms[index].lookup.batch;
                        b.current = None;
                        b.current_deadline = None;
                        b.outcomes.push(BatchOutcome {
                            room_name: cur_name,
                            fetched,
                            error: None,
                        });
                        advance_hosts.push(index);
                    }
                    "commandFailed" => {
                        let kind = data["kind"].as_str().unwrap_or_default();
                        if kind == "fetchHistory"
                            && remote_room.is_none_or(|id| id == cur_remote_id)
                        {
                            let msg = data["message"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .unwrap_or("拉取失败");
                            let b = &mut chat.rooms[index].lookup.batch;
                            b.current = None;
                            b.current_deadline = None;
                            b.outcomes.push(BatchOutcome {
                                room_name: cur_name,
                                fetched: 0,
                                error: Some(msg.into()),
                            });
                            advance_hosts.push(index);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    for host_index in advance_hosts {
        if chat.rooms[host_index].lookup.batch.running {
            dispatch_next_batch(chat, host_index);
        }
    }
}
