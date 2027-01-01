//! 提问式上报的待答记录、回复匹配与 SSE 状态快照。
//!
//! 所有状态只在内存中保存并有界：每账号与全局都限制记录数，过期/取消/已答的终态
//! 记录保留到被容量淘汰；状态变化通过 `watch` 通道推送给每个 SSE 连接，晚到的
//! 订阅者先拿到当前完整快照，终态后流结束。回复正文只进入 answered 快照，
//! 不写入日志。

use crate::bridge::gateway::InboundMessage;
use axum::body::Bytes;
use futures_util::Stream;
use futures_util::stream;
use rand::distr::{Alphanumeric, SampleString};
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::convert::Infallible;
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// 每个账号最多保留的提问记录数（含终态，超限时优先淘汰最早的终态）。
pub const MAX_ASKS_PER_ACCOUNT: usize = 32;
/// 全部账号合计最多保留的提问记录数。
pub const MAX_ASKS_GLOBAL: usize = 256;
/// 提问未指定 `timeout_seconds` 时的默认等待时长（秒）。
pub const DEFAULT_ASK_TIMEOUT_SECONDS: f64 = 300.0;
/// `timeout_seconds` 允许的最大值（秒，24 小时）。
pub const MAX_ASK_TIMEOUT_SECONDS: f64 = 24.0 * 60.0 * 60.0;
/// 自发回显等待绑定的最长记录时间；超过后出站记录被惰性清理。
const ECHO_WAIT_TTL: Duration = Duration::from_secs(120);
/// 同一账号同一房间最多保留的待回显出站记录数。
const MAX_OUTBOUND_PER_ROOM: usize = 64;

/// 提问状态；终态为 answered / expired / cancelled。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AskState {
    Pending,
    Answered,
    Expired,
    Cancelled,
}

impl AskState {
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending)
    }
}

/// 有效回复定案后的答案快照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AskAnswer {
    /// 回复原文；只存在内存快照中，不写日志。
    pub text: String,
    pub sender_id: i64,
    pub sender_name: String,
    pub room_id: i64,
    pub message_id: String,
    /// RFC3339 UTC 时间。
    pub answered_at: String,
}

/// 对外展示的提问完整状态快照；SSE 的每条 `data` 都是这个对象。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AskSnapshot {
    pub ask_id: String,
    pub state: AskState,
    /// 过期时间（RFC3339 UTC）；终态后保留原定过期时间。
    pub expires_at: String,
    /// 仅 answered 状态携带答案。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<AskAnswer>,
}

/// 创建提问时的冲突/容量错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskCreateError {
    /// 同账号同房间已有未决提问。
    Conflict,
    /// 该账号或全局待答记录达到上限且没有可淘汰的终态。
    Full,
}

/// 查询、订阅或取消时找不到提问；包含「提问属于其他账号」的隔离情形。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskLookupError {
    NotFound,
}

struct AskRecord {
    account: usize,
    room_id: i64,
    responders: Option<HashSet<i64>>,
    created_at: Instant,
    deadline: Instant,
    bound_message_id: Option<String>,
    snapshot: AskSnapshot,
    updates: watch::Sender<AskSnapshot>,
}

struct OutboundRecord {
    ask_id: Option<String>,
    at: Instant,
}

#[derive(Default)]
struct AskStoreInner {
    asks: HashMap<String, AskRecord>,
    pending_rooms: HashSet<(usize, i64)>,
    outbound: HashMap<(usize, i64), VecDeque<OutboundRecord>>,
}

/// 全部提问的共享内存存储。
#[derive(Default)]
pub struct AskStore {
    inner: std::sync::Mutex<AskStoreInner>,
}

fn timestamp(duration: Duration) -> String {
    let deadline = chrono::Utc::now()
        + chrono::Duration::from_std(duration).unwrap_or_else(|_| chrono::Duration::seconds(300));
    deadline.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn now_timestamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn random_id() -> String {
    Alphanumeric.sample_string(&mut rand::rng(), 32)
}

impl AskStore {
    pub fn pending_count(&self, account: usize) -> usize {
        self.lock()
            .pending_rooms
            .iter()
            .filter(|(owner, _)| *owner == account)
            .count()
    }

    /// 创建一条待答提问；同账号同房间已有未决提问返回冲突，容量满返回 Full。
    pub fn create(
        &self,
        account: usize,
        room_id: i64,
        responders: Option<HashSet<i64>>,
        timeout: Duration,
    ) -> Result<(String, watch::Receiver<AskSnapshot>), AskCreateError> {
        let now = Instant::now();
        let mut inner = self.lock();
        if inner.pending_rooms.contains(&(account, room_id)) {
            return Err(AskCreateError::Conflict);
        }
        let AskStoreInner { asks, .. } = &mut *inner;
        // 先淘汰最早的终态记录；若仍满且全是未决提问则拒绝，保证内存有界。
        loop {
            let account_count = asks.values().filter(|ask| ask.account == account).count();
            if account_count < MAX_ASKS_PER_ACCOUNT && asks.len() < MAX_ASKS_GLOBAL {
                break;
            }
            let victim = if account_count >= MAX_ASKS_PER_ACCOUNT {
                // 每账号上限只淘汰本账号最早的终态；本账号全是未决时不能牺牲其他账号历史。
                asks.iter()
                    .filter(|(_, ask)| ask.account == account && ask.snapshot.state.is_terminal())
                    .min_by_key(|(_, ask)| ask.created_at)
                    .map(|(id, _)| id.clone())
            } else {
                asks.iter()
                    .filter(|(_, ask)| ask.snapshot.state.is_terminal())
                    .min_by_key(|(_, ask)| ask.created_at)
                    .map(|(id, _)| id.clone())
            };
            let Some(victim) = victim else {
                return Err(AskCreateError::Full);
            };
            asks.remove(&victim);
        }
        let ask_id = loop {
            let id = random_id();
            if !inner.asks.contains_key(&id) {
                break id;
            }
        };
        let snapshot = AskSnapshot {
            ask_id: ask_id.clone(),
            state: AskState::Pending,
            expires_at: timestamp(timeout),
            answer: None,
        };
        let (updates, receiver) = watch::channel(snapshot.clone());
        let record = AskRecord {
            account,
            room_id,
            responders,
            created_at: now,
            deadline: now + timeout,
            bound_message_id: None,
            snapshot,
            updates,
        };
        let AskStoreInner {
            asks,
            pending_rooms,
            ..
        } = &mut *inner;
        asks.insert(ask_id.clone(), record);
        pending_rooms.insert((account, room_id));
        Ok((ask_id, receiver))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, AskStoreInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 若提问仍在等待且已到截止时间，转为 expired 并通知订阅者。
    fn expire_locked(inner: &mut AskStoreInner, ask_id: &str, now: Instant) {
        let AskStoreInner {
            asks,
            pending_rooms,
            ..
        } = inner;
        let Some(record) = asks.get_mut(ask_id) else {
            return;
        };
        if record.snapshot.state == AskState::Pending && now >= record.deadline {
            record.snapshot.state = AskState::Expired;
            pending_rooms.remove(&(record.account, record.room_id));
            let _ = record.updates.send_replace(record.snapshot.clone());
        }
    }

    /// 扫描所有待答记录并让到期项转为 expired，由后台定时任务周期性调用。
    pub fn expire_due(&self) {
        let now = Instant::now();
        let mut inner = self.lock();
        let expired = inner
            .asks
            .iter()
            .filter(|(_, record)| {
                record.snapshot.state == AskState::Pending && now >= record.deadline
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for ask_id in expired {
            Self::expire_locked(&mut inner, &ask_id, now);
        }
    }

    /// 账号断线、重连换代或被注销后不再就绪：取消该账号尚未定案的提问，
    /// 让等待中的 SSE 立即收到 cancelled 终态而不是拖到 TTL。
    pub fn cancel_unready(&self, mut ready: impl FnMut(usize) -> bool) {
        let mut inner = self.lock();
        let AskStoreInner {
            asks,
            pending_rooms,
            ..
        } = &mut *inner;
        let mut cancelled_rooms = Vec::new();
        for record in asks.values_mut() {
            if record.snapshot.state == AskState::Pending && !ready(record.account) {
                record.snapshot.state = AskState::Cancelled;
                cancelled_rooms.push((record.account, record.room_id));
                let _ = record.updates.send_replace(record.snapshot.clone());
            }
        }
        for key in cancelled_rooms {
            pending_rooms.remove(&key);
        }
    }

    /// 创建提问后的发送失败清理：仅移除仍未定案的待答记录并释放房间占位。
    pub fn discard_pending(&self, ask_id: &str) {
        let mut inner = self.lock();
        let AskStoreInner {
            asks,
            pending_rooms,
            ..
        } = &mut *inner;
        if asks
            .get(ask_id)
            .is_some_and(|record| record.snapshot.state == AskState::Pending)
            && let Some(record) = asks.remove(ask_id)
        {
            pending_rooms.remove(&(record.account, record.room_id));
        }
    }

    /// 读取某账号的提问即时完整快照；其他账号的提问按不存在处理。
    pub fn snapshot(&self, account: usize, ask_id: &str) -> Result<AskSnapshot, AskLookupError> {
        let mut inner = self.lock();
        Self::expire_locked(&mut inner, ask_id, Instant::now());
        inner
            .asks
            .get(ask_id)
            .filter(|record| record.account == account)
            .map(|record| record.snapshot.clone())
            .ok_or(AskLookupError::NotFound)
    }

    /// 订阅某账号提问的状态变化：返回当前快照与后续变化接收端。
    pub fn subscribe(
        &self,
        account: usize,
        ask_id: &str,
    ) -> Result<(AskSnapshot, watch::Receiver<AskSnapshot>), AskLookupError> {
        let mut inner = self.lock();
        Self::expire_locked(&mut inner, ask_id, Instant::now());
        let record = inner
            .asks
            .get(ask_id)
            .filter(|record| record.account == account)
            .ok_or(AskLookupError::NotFound)?;
        Ok((record.snapshot.clone(), record.updates.subscribe()))
    }

    /// 取消某账号的未决提问并唤醒 SSE；终态提问原样返回，重复取消幂等。
    pub fn cancel(&self, account: usize, ask_id: &str) -> Result<AskSnapshot, AskLookupError> {
        let mut inner = self.lock();
        Self::expire_locked(&mut inner, ask_id, Instant::now());
        let AskStoreInner {
            asks,
            pending_rooms,
            ..
        } = &mut *inner;
        let record = asks
            .get_mut(ask_id)
            .filter(|record| record.account == account)
            .ok_or(AskLookupError::NotFound)?;
        if record.snapshot.state == AskState::Pending {
            record.snapshot.state = AskState::Cancelled;
            pending_rooms.remove(&(record.account, record.room_id));
            let _ = record.updates.send_replace(record.snapshot.clone());
        }
        Ok(record.snapshot.clone())
    }

    /// 记下一次即将提交的出站消息，用于按发送顺序匹配机器人自发回显。
    pub fn note_outbound(&self, account: usize, room_id: i64, ask_id: Option<String>) {
        let mut inner = self.lock();
        let queue = inner.outbound.entry((account, room_id)).or_default();
        let now = Instant::now();
        queue.retain(|record| now.duration_since(record.at) <= ECHO_WAIT_TTL);
        while queue.len() >= MAX_OUTBOUND_PER_ROOM {
            queue.pop_front();
        }
        queue.push_back(OutboundRecord { ask_id, at: now });
    }

    /// 明确发送失败时撤销尚未产生回显的出站记录；结果未知时保留以消费迟到回显。
    pub fn forget_outbound(&self, account: usize, room_id: i64, ask_id: Option<&str>) {
        let mut inner = self.lock();
        let Some(queue) = inner.outbound.get_mut(&(account, room_id)) else {
            return;
        };
        if let Some(position) = queue
            .iter()
            .position(|record| record.ask_id.as_deref() == ask_id)
        {
            queue.remove(position);
        }
        if queue.is_empty() {
            inner.outbound.remove(&(account, room_id));
        }
    }

    /// 自发 addMessage 回显到达：按房间 FIFO 认领最早的出站记录并绑定提问远端 msg_id。
    fn bind_echo_locked(inner: &mut AskStoreInner, inbound: &InboundMessage) {
        let now = Instant::now();
        let AskStoreInner { asks, outbound, .. } = inner;
        let Some(queue) = outbound.get_mut(&(inbound.account, inbound.room_id)) else {
            return;
        };
        queue.retain(|record| now.duration_since(record.at) <= ECHO_WAIT_TTL);
        let Some(record) = queue.pop_front() else {
            return;
        };
        if let Some(ask_id) = record.ask_id
            && let Some(ask) = asks.get_mut(&ask_id)
            && ask.account == inbound.account
            && ask.room_id == inbound.room_id
            && ask.snapshot.state == AskState::Pending
            && ask.bound_message_id.is_none()
        {
            ask.bound_message_id = Some(inbound.msg_id.clone());
        }
    }

    /// 处理一条入站消息：自发回显只绑定消息 ID，对端有效回复按规则定案。
    ///
    /// 匹配规则：系统/撤回/隐藏消息一律忽略；群聊只认 `reply.msg_id` 等于已绑定
    /// 提问消息 ID 的回复；私聊认待答期间对端下一条消息；配置 responders 时只收
    /// 名单内 QQ；首个有效回复定案后后续回复忽略；过期或取消后的回复丢弃。
    pub fn receive(&self, inbound: &InboundMessage, uin: Option<i64>) {
        if inbound.system || inbound.recalled || inbound.hidden {
            return;
        }
        let mut inner = self.lock();
        if uin == Some(inbound.sender_id) {
            Self::bind_echo_locked(&mut inner, inbound);
            return;
        }
        let now = Instant::now();
        let AskStoreInner {
            asks,
            pending_rooms,
            ..
        } = &mut *inner;
        let Some((ask_id, record)) = asks.iter_mut().find(|(_, ask)| {
            ask.account == inbound.account
                && ask.room_id == inbound.room_id
                && ask.snapshot.state == AskState::Pending
        }) else {
            return;
        };
        if now >= record.deadline {
            record.snapshot.state = AskState::Expired;
            pending_rooms.remove(&(record.account, record.room_id));
            let _ = record.updates.send_replace(record.snapshot.clone());
            return;
        }
        let Some(bound) = record.bound_message_id.as_deref() else {
            return;
        };
        if inbound.room_id < 0 {
            let replies_to_bound = inbound
                .reply
                .as_ref()
                .is_some_and(|reply| reply.msg_id == bound);
            if !replies_to_bound {
                return;
            }
        } else if inbound.room_id <= 0 {
            return;
        }
        if record
            .responders
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(&inbound.sender_id))
        {
            return;
        }
        record.snapshot.state = AskState::Answered;
        record.snapshot.answer = Some(AskAnswer {
            text: inbound.content.clone(),
            sender_id: inbound.sender_id,
            sender_name: inbound.sender_name.clone(),
            room_id: inbound.room_id,
            message_id: inbound.msg_id.clone(),
            answered_at: now_timestamp(),
        });
        pending_rooms.remove(&(record.account, record.room_id));
        let _ = record.updates.send_replace(record.snapshot.clone());
        let _ = ask_id;
    }
}

/// 把一次提问的 watch 通道转成 SSE 字节流：先推当前快照，每次变化推完整快照，
/// 终态快照发送后结束流。不做 Last-Event-ID 补发，也不支持跨提问全局流。
pub fn sse_stream(
    rx: watch::Receiver<AskSnapshot>,
) -> impl Stream<Item = Result<Bytes, Infallible>> + Send + 'static {
    stream::unfold((rx, true, false), |(mut rx, first, done)| async move {
        if done {
            return None;
        }
        if !first && rx.changed().await.is_err() {
            return None;
        }
        let snapshot = rx.borrow_and_update().clone();
        let terminal = snapshot.state.is_terminal();
        let data = serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".to_string());
        let frame = Bytes::from(format!("event: state\ndata: {data}\n\n"));
        Some((Ok(frame), (rx, false, terminal)))
    })
}
