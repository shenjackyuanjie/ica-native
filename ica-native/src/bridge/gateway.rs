//! 跨任务共享的账号状态与代际句柄网关。
//!
//! UI 线程在应用事件时同步更新这里的状态；Noticer 的 tokio 任务通过它判断
//! 账号是否就绪、目标房间是否在完整目录内，并把发送请求投递到当前代际的句柄。
//! 连接切换或断开时旧代际句柄立即失效，在途命令的 oneshot 由协议层发送任务丢弃。

use crate::ica::{
    BridgeEvent, BridgeEventKind as Event, BridgeHandle, IcaCommand, NoticerSendPayload,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::{mpsc, oneshot};

/// 入站消息引用的被回复消息摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundReply {
    pub msg_id: String,
    pub content: String,
    pub sender_name: String,
}

/// 旁路投递给 Noticer 的入站消息；只在身份确认且消息实际进入事件处理后发出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundMessage {
    pub account: usize,
    pub generation: u64,
    pub msg_id: String,
    pub room_id: i64,
    pub sender_id: i64,
    pub sender_name: String,
    pub content: String,
    pub reply: Option<InboundReply>,
    /// 消息被标记为撤回。
    pub recalled: bool,
    /// 消息被隐藏。
    pub hidden: bool,
    /// 系统消息。
    pub system: bool,
}

/// 某账号对外可见的状态快照。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountStatus {
    pub bridge_key: String,
    pub authenticated: bool,
    pub online: bool,
    pub identity_confirmed: bool,
    pub rooms_ready: bool,
    pub uin: Option<i64>,
    pub room_count: usize,
}

impl AccountStatus {
    /// 鉴权、在线、身份确认与房间目录同步全部完成才算就绪。
    pub fn ready(&self) -> bool {
        self.authenticated && self.online && self.identity_confirmed && self.rooms_ready
    }
}

/// 网关提交失败原因：账号未就绪，或当前代际句柄已关闭。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    NotReady,
    Closed,
}

#[derive(Default)]
struct AccountState {
    bridge_key: String,
    authenticated: bool,
    online: bool,
    uin: Option<i64>,
    rooms_ready: bool,
    rooms: HashSet<i64>,
    handle: Option<BridgeHandle>,
    generation: u64,
}

impl AccountState {
    fn ready(&self) -> bool {
        self.authenticated && self.online && self.uin.is_some() && self.rooms_ready
    }

    fn reset(&mut self, clear_handle: bool) {
        self.authenticated = false;
        self.online = false;
        self.uin = None;
        self.rooms_ready = false;
        self.rooms.clear();
        if clear_handle {
            self.handle = None;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn observe_online_data(&mut self, data: &Value) {
        let identity = data.get("uin").and_then(Value::as_i64).filter(|id| *id > 0);
        self.uin = identity;
        match data.get("online").and_then(Value::as_bool) {
            Some(false) => self.reset(true),
            Some(true) | None => self.online = true,
        }
    }
}

#[derive(Default)]
struct GatewayInner {
    accounts: HashMap<usize, AccountState>,
    inbound: Option<mpsc::UnboundedSender<InboundMessage>>,
}

/// 共享账号状态与发送句柄网关。
#[derive(Default)]
pub struct Gateway {
    inner: Mutex<GatewayInner>,
}

impl Gateway {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, GatewayInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 注册启用账号条目；初始为未就绪且没有可用句柄。
    pub fn register(&self, account: usize, bridge_key: String) {
        self.lock().accounts.insert(
            account,
            AccountState {
                bridge_key,
                ..AccountState::default()
            },
        );
    }

    /// 更新账号对应的稳定配置标识。
    pub fn set_key(&self, account: usize, bridge_key: String) {
        if let Some(state) = self.lock().accounts.get_mut(&account) {
            state.bridge_key = bridge_key;
        }
    }

    /// 只按启动时注册的稳定标识查找；未注册或标识不唯一时不能绑定 Noticer 权限。
    pub fn account_for_key(&self, key: &str) -> Option<usize> {
        let inner = self.lock();
        let mut accounts = inner
            .accounts
            .iter()
            .filter(|(_, state)| state.bridge_key == key);
        let (&account, _) = accounts.next()?;
        accounts.next().is_none().then_some(account)
    }

    /// 账号被注销或停止时清掉状态与句柄。
    pub fn remove_account(&self, account: usize) {
        self.lock().accounts.remove(&account);
    }

    /// 接入 Noticer 的入站消息接收端；没有订阅者时旁路直接丢弃消息。
    pub fn attach_inbound(&self) -> mpsc::UnboundedReceiver<InboundMessage> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.lock().inbound = Some(tx);
        rx
    }

    /// 非阻塞投递一条入站消息。
    pub fn publish_inbound(&self, message: InboundMessage) {
        let sender = self.lock().inbound.clone();
        if let Some(sender) = sender {
            let _ = sender.send(message);
        }
    }

    /// 安装当前代际句柄并推进代际号。
    pub fn install_handle(&self, account: usize, handle: BridgeHandle) {
        if let Some(state) = self.lock().accounts.get_mut(&account) {
            state.generation = state.generation.wrapping_add(1);
            state.handle = Some(handle);
        }
    }

    /// 同步清空就绪状态；`clear_handle` 为真时一并让当前句柄失效。
    pub fn reset_connection(&self, account: usize, clear_handle: bool) {
        if let Some(state) = self.lock().accounts.get_mut(&account) {
            state.reset(clear_handle);
        }
    }

    /// 消费一条已经通过身份门禁并进入事件应用的协议事件。
    pub fn observe(&self, account: usize, event: &BridgeEvent) {
        let mut inner = self.lock();
        let Some(state) = inner.accounts.get_mut(&account) else {
            return;
        };
        let payload = event.payload();
        match &event.kind {
            Event::AuthSucceed(_) => state.authenticated = true,
            Event::Message(_) => match payload
                .as_array()
                .and_then(|values| values.first())
                .and_then(Value::as_str)
            {
                Some("authSucceed") => state.authenticated = true,
                Some("authFailed" | "authRequired") => state.reset(true),
                _ => {}
            },
            Event::AuthFailed(_)
            | Event::RequestSetup(_)
            | Event::SetOffline(_)
            | Event::SocketDisconnected(_)
            | Event::SocketConnectFailed(_)
            | Event::SocketReconnectExhausted(_)
            | Event::Fatal(_)
            | Event::SocketConnecting(_) => state.reset(true),
            Event::SocketReconnecting(_) | Event::RequireAuth(_) => state.reset(false),
            Event::OnlineData(_) => {
                let data = payload
                    .as_array()
                    .and_then(|values| values.first())
                    .unwrap_or(payload);
                state.observe_online_data(data);
            }
            Event::SetOnline(_) => state.online = true,
            Event::SetAllRooms(_) => {
                let rooms = payload
                    .as_array()
                    .and_then(|values| values.first())
                    .and_then(Value::as_array);
                if let Some(rooms) = rooms {
                    state.rooms = rooms
                        .iter()
                        .filter_map(|room| room.get("roomId").and_then(Value::as_i64))
                        .collect();
                    state.rooms_ready = true;
                }
            }
            Event::UpdateRoom(_) => {
                if let Some(room_id) = payload
                    .as_array()
                    .and_then(|values| values.first())
                    .and_then(|room| room.get("roomId"))
                    .and_then(Value::as_i64)
                {
                    state.rooms.insert(room_id);
                }
            }
            _ => {}
        }
    }

    pub fn status(&self, account: usize) -> Option<AccountStatus> {
        let inner = self.lock();
        let state = inner.accounts.get(&account)?;
        Some(AccountStatus {
            bridge_key: state.bridge_key.clone(),
            authenticated: state.authenticated,
            online: state.online,
            identity_confirmed: state.uin.is_some(),
            rooms_ready: state.rooms_ready,
            uin: state.uin,
            room_count: state.rooms.len(),
        })
    }

    pub fn ready(&self, account: usize) -> bool {
        self.lock()
            .accounts
            .get(&account)
            .is_some_and(AccountState::ready)
    }

    pub fn contains_room(&self, account: usize, room_id: i64) -> bool {
        self.lock()
            .accounts
            .get(&account)
            .is_some_and(|state| state.rooms.contains(&room_id))
    }

    pub fn uin(&self, account: usize) -> Option<i64> {
        self.lock()
            .accounts
            .get(&account)
            .and_then(|state| state.uin)
    }

    pub fn generation(&self, account: usize) -> u64 {
        self.lock()
            .accounts
            .get(&account)
            .map_or(0, |state| state.generation)
    }

    /// 用当前代际句柄提交一条 Noticer 发送命令，返回发送结果回执。
    pub fn submit(
        &self,
        account: usize,
        payload: NoticerSendPayload,
    ) -> Result<oneshot::Receiver<Result<(), String>>, SubmitError> {
        let inner = self.lock();
        let state = inner
            .accounts
            .get(&account)
            .filter(|state| state.ready())
            .ok_or(SubmitError::NotReady)?;
        let handle = state.handle.as_ref().ok_or(SubmitError::NotReady)?;
        let (result_tx, result_rx) = oneshot::channel();
        match handle.send(IcaCommand::SendNoticerMessage { payload, result_tx }) {
            Ok(()) => Ok(result_rx),
            Err(_) => Err(SubmitError::Closed),
        }
    }
}
