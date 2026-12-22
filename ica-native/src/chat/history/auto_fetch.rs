//! 登录完成后为最近一周有消息的账号会话补拉历史：按账号串行、单账号单飞、跟随连接代际。
//!
//! 自动拉取只读取已保存偏好 `fetch_history_on_start`；静默模式关闭进度提示。
//! 响应沿用 Bridge 的 `setMessages` 合并语义，只补新消息，不清空已加载历史。

#[cfg(test)]
#[path = "tests/auto_fetch.rs"]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, Room};

const ROOM_TIMEOUT: Duration = Duration::from_secs(25);
const NOTICE_HOLD: Duration = Duration::from_secs(6);
const RECENT_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

#[derive(Default)]
pub struct State {
    accounts: HashMap<usize, Account>,
    /// 应用唤醒器：等待中的请求超时要靠它把 update 叫醒，不能只等用户输入触发重绘。
    pub waker: Option<cpui::Waker>,
}

struct Account {
    generation: u64,
    uin: Option<i64>,
    queue: VecDeque<Job>,
    active: Option<Job>,
    deadline: Option<Instant>,
    notice: Option<String>,
    total: usize,
    done: usize,
    failed: usize,
    finished: bool,
    finished_at: Option<Instant>,
}

#[derive(Clone)]
struct Job {
    room_id: i64,
    remote_id: i64,
    name: String,
}

/// 每帧推进：识别新就绪的账号、启动队列、处理超时并继续下一个。
pub fn tick(chat: &mut Chat) {
    advance(
        chat,
        Instant::now(),
        chrono::Local::now().timestamp_millis(),
    );
}

fn advance(chat: &mut Chat, now: Instant, now_ms: i64) {
    let mut state = std::mem::take(&mut chat.history.auto);
    advance_state(chat, &mut state, now, now_ms);
    chat.history.auto = state;
}

fn advance_state(chat: &mut Chat, state: &mut State, now: Instant, now_ms: i64) {
    let enabled = chat.preferences.committed_reading().fetch_history_on_start;
    if !enabled || chat.bridge.is_none() {
        if chat.bridge.is_some() {
            let active: Vec<usize> = state
                .accounts
                .iter()
                .filter(|(_, account)| account.active.is_some() || !account.queue.is_empty())
                .map(|(&account, _)| account)
                .collect();
            for account in active {
                let _ = chat.dispatch_account(account, IcaCommand::StopFetchingHistory);
            }
        }
        state.accounts.clear();
        return;
    }
    let ready: Vec<(usize, u64, Option<i64>)> = if let Some(bridge) = chat.bridge.as_ref() {
        bridge
            .accounts()
            .into_iter()
            .map(|account| {
                (
                    account,
                    bridge.generation(account),
                    bridge.account_uid(account),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    // 断线或重连换代的账号立即作废：旧队列、在途请求与提示一起清掉，会话消息原样保留。
    state.accounts.retain(|account, entry| {
        ready
            .iter()
            .any(|(id, generation, _)| id == account && *generation == entry.generation)
    });
    for &(account, generation, uin) in &ready {
        if state.accounts.contains_key(&account) {
            continue;
        }
        // 以该账号的首次房间快照为准：列表还没到就不建空任务，迟到到达后下一帧照常接纳。
        let snapshot_ready = chat.rooms.iter().any(|room| {
            room.account == account && !room.hidden && room.remote_id != 0 && !room.name.is_empty()
        });
        if !snapshot_ready {
            continue;
        }
        let queue = queue_for(chat, account, now_ms);
        let total = queue.len();
        state.accounts.insert(
            account,
            Account {
                generation,
                uin,
                queue,
                active: None,
                deadline: None,
                notice: None,
                total,
                done: 0,
                failed: 0,
                finished: false,
                finished_at: None,
            },
        );
    }
    let mut accounts: Vec<usize> = state.accounts.keys().copied().collect();
    accounts.sort_unstable();
    for account in accounts {
        let Some(mut entry) = state.accounts.remove(&account) else {
            continue;
        };
        pump(chat, &mut entry, account, now, state.waker.as_ref());
        state.accounts.insert(account, entry);
    }
}

/// 最近一周有消息且未暂停自动拉取的会话：私聊在前、群聊在后，同类按活跃时间倒序。
fn queue_for(chat: &Chat, account: usize, now_ms: i64) -> VecDeque<Job> {
    let mut rooms: Vec<&Room> = chat
        .rooms
        .iter()
        .filter(|room| {
            room.account == account
                && !room.hidden
                && room.remote_id != 0
                && !room.name.is_empty()
                && room.activity_ms > 0
                && now_ms.saturating_sub(room.activity_ms) <= RECENT_WINDOW_MS
                && !chat
                    .bridge
                    .as_ref()
                    .is_some_and(|bridge| bridge.latest_history_paused(room))
        })
        .collect();
    rooms.sort_by(|a, b| {
        (a.remote_id < 0)
            .cmp(&(b.remote_id < 0))
            .then_with(|| b.activity_ms.cmp(&a.activity_ms))
            .then_with(|| a.id.cmp(&b.id))
    });
    rooms
        .into_iter()
        .map(|room| Job {
            room_id: room.id,
            remote_id: room.remote_id,
            name: room.name.clone(),
        })
        .collect()
}

fn pump(
    chat: &mut Chat,
    entry: &mut Account,
    account: usize,
    now: Instant,
    waker: Option<&cpui::Waker>,
) {
    if let Some(deadline) = entry.deadline
        && now >= deadline
    {
        if entry.active.take().is_some() {
            entry.failed += 1;
        }
        entry.deadline = None;
        entry.notice = None;
    }
    if let Some(active) = &entry.active {
        let exists = chat
            .rooms
            .iter()
            .any(|room| room.id == active.room_id && room.account == account);
        if !exists {
            entry.active = None;
            entry.deadline = None;
            entry.notice = None;
            entry.failed += 1;
        }
    }
    let mut deferred = 0usize;
    let round = entry.queue.len().max(1);
    loop {
        if entry.active.is_some() {
            break;
        }
        let Some(job) = entry.queue.pop_front() else {
            if !entry.finished {
                entry.finished = true;
                entry.finished_at = Some(now);
                // 完成摘要只保留一小会儿；没有输入时也把它到点收起。
                if entry.total > 0
                    && let Some(waker) = waker
                    && let Some(bridge) = chat.bridge.as_ref()
                {
                    bridge.wake_after(NOTICE_HOLD, waker.clone());
                }
            }
            break;
        };
        let current = chat
            .bridge
            .as_ref()
            .map(|bridge| bridge.generation(account));
        if current != Some(entry.generation) {
            entry.queue.clear();
            entry.deadline = None;
            entry.notice = None;
            return;
        }
        let Some(index) = chat.rooms.iter().position(|room| {
            room.id == job.room_id && room.account == account && room.remote_id == job.remote_id
        }) else {
            entry.failed += 1;
            continue;
        };
        let room = &chat.rooms[index];
        // 与已有首屏/上翻/漫游/批量拉取互斥，避免同一会话并发请求；稍后的帧再轮到它。
        let batching = chat
            .rooms
            .iter()
            .any(|other| other.account == account && other.lookup.batch.running);
        if room.loading || room.lookup.roam.fetching() || batching {
            entry.queue.push_back(job);
            deferred += 1;
            if deferred >= round {
                break;
            }
            continue;
        }
        deferred = 0;
        let loaded = room.messages.len();
        let remote_id = job.remote_id;
        let command = |_| IcaCommand::FetchLatestHistory {
            room_id: remote_id,
            current_loaded_messages: loaded,
        };
        match chat.dispatch(index, command) {
            Ok(()) => {
                entry.active = Some(job);
                entry.deadline = Some(now + ROOM_TIMEOUT);
                entry.notice = None;
                // 响应可能永远不来：预先挂好超时唤醒，让下一帧 update 能结算并继续队列。
                if let Some(waker) = waker
                    && let Some(bridge) = chat.bridge.as_ref()
                {
                    bridge.wake_after(ROOM_TIMEOUT, waker.clone());
                }
                break;
            }
            Err(_) => entry.failed += 1,
        }
    }
}

fn extract_notice(data: &Value) -> Option<String> {
    if let Some(text) = data.as_str() {
        let text = text.trim();
        return (!text.is_empty()).then(|| text.to_owned());
    }
    for key in ["message", "text", "title", "content"] {
        if let Some(text) = data.get(key).and_then(Value::as_str) {
            let text = text.trim();
            if !text.is_empty() {
                return Some(text.to_owned());
            }
        }
    }
    None
}

/// 观察历史拉取响应；只接受当前账号身份与当前连接代际发出的任务。
pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let Ok(account) = event.bridge_key.parse::<usize>() else {
        return;
    };
    let Some(entry) = chat.history.auto.accounts.get_mut(&account) else {
        return;
    };
    if entry.uin != Some(uin) {
        return;
    }
    let name = event.name();
    let data = event.payload().get(0).unwrap_or_else(|| event.payload());
    // 本地首屏与单条恢复的 ACK 不是 Bridge 广播的漫游结果。
    if name == "setMessages"
        && (data["latestFetch"].as_bool() == Some(true) || data["compact"].as_bool() == Some(true))
    {
        return;
    }
    let remote = data.get("roomId").and_then(Value::as_i64);
    match name {
        "notifyMessage" => {
            if entry.active.is_some()
                && let Some(text) = extract_notice(data)
            {
                entry.notice = Some(text);
            }
        }
        // fetchHistory 的完成回执是该会话的 setMessages；sendMessage 等其它操作也会广播
        // closeLoading，appendOlderMessages 则只属于上翻分页，都不能拿来结算自动补拉。
        "setMessages" => {
            if let Some(active) = &entry.active
                && remote == Some(active.remote_id)
            {
                entry.active = None;
                entry.deadline = None;
                entry.notice = None;
                entry.done += 1;
            }
        }
        "commandFailed" => {
            let kind = data["kind"].as_str().unwrap_or_default();
            if kind == "fetchHistory"
                && let Some(active) = &entry.active
                && remote.is_none_or(|id| id == active.remote_id)
            {
                entry.active = None;
                entry.deadline = None;
                entry.notice = None;
                entry.failed += 1;
            }
        }
        _ => {}
    }
}

/// 连接重置/注销时只清掉该账号的自动拉取进度，不触碰已有消息。
pub fn on_reset(chat: &mut Chat, account: usize) {
    chat.history.auto.accounts.remove(&account);
}

/// 头部状态栏的自动拉取提示；静默模式一律不显示。
pub fn notice(chat: &Chat) -> Option<String> {
    if chat.preferences.committed_reading().silent_fetch_history {
        return None;
    }
    let now = Instant::now();
    let mut accounts: Vec<_> = chat.history.auto.accounts.iter().collect();
    accounts.sort_by_key(|(account, _)| **account);
    let bridge = chat.bridge.as_ref();
    let mut lines = Vec::new();
    for (account, entry) in accounts {
        if entry.total == 0 {
            continue;
        }
        if let Some(active) = &entry.active {
            let current = (entry.done + entry.failed + 1).min(entry.total);
            let detail = entry.notice.clone().unwrap_or_else(|| active.name.clone());
            let identity = account_identity(bridge, *account);
            lines.push(format!(
                "{identity} 正在获取历史消息 {current}/{} · {detail}",
                entry.total
            ));
        } else if entry.finished
            && entry.finished_at.is_some_and(|at| {
                now.checked_duration_since(at)
                    .is_some_and(|held| held < NOTICE_HOLD)
            })
        {
            let identity = account_identity(bridge, *account);
            lines.push(format!(
                "{identity} 历史消息获取完成：{} 个会话，成功 {}，失败 {}",
                entry.total, entry.done, entry.failed
            ));
        }
    }
    (!lines.is_empty()).then(|| lines.join("；"))
}

fn account_identity(bridge: Option<&crate::bridge::Bridge>, account: usize) -> String {
    bridge
        .map(|bridge| bridge.account_label(account))
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| format!("账号 {account}"))
}
