//! 桌面 UI 只持有命令句柄和事件接收端；显式连接才创建运行时、读配置。

pub mod config;
mod events;
mod messages;
#[cfg(test)]
#[path = "bridge/tests/mod.rs"]
mod tests;

use crate::groups::Groups;
use crate::ica::{self, BridgeEvent, BridgeHandle, IcaCommand};
use crate::media::Loader;
use crate::model::{Message, Picture, Room};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path, sync::Arc, time::Duration};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot},
};

type Wake = Arc<dyn Fn() + Send + Sync>;
type Outcome = Result<(), &'static str>;

pub struct Bridge {
    pub group_options: config::GroupOptions,
    sessions: HashMap<usize, Session>,
    incoming: mpsc::Receiver<BridgeEvent>,
    #[cfg(test)]
    inject_tx: mpsc::Sender<BridgeEvent>,
    events: mpsc::UnboundedSender<BridgeEvent>,
    wake: Wake,
    next_room: i64,
    next_message: u64,
    next_request: u64,
    media_changed: bool,
    loader: Loader,
    pub refresh_windows: bool,
    runtime: Runtime,
}

struct Session {
    handle: BridgeHandle,
    _stop: oneshot::Sender<()>,
    ready: bool,
    identity_confirmed: bool,
    waiting: Vec<BridgeEvent>,
    user: Option<i64>,
    // 仅真实连接持有，确认身份后消费一次；内存测试永不接触用户目录。
    group_endpoint: Option<[u8; 32]>,
    // 撤回通知可能早于历史页到达。只保留各账号的屏蔽键，不留原文。
    redactions: messages::Redactions,
    // 协议 roomId 只在该连接内部有意义，不可直接用作 UI 键。
    rooms: HashMap<i64, Conversation>,
}

#[derive(Default)]
struct Conversation {
    local_id: i64,
    snapshot: bool,
    request: Option<u64>,
    pending: Option<Pending>,
}

// commandFailed 只有房间号。并发多条时不猜哪条失败，绝不自动重发。
enum Pending {
    Single {
        text: String,
        images: Vec<Picture>,
        reply_id: Option<u64>,
    },
    Ambiguous,
}

impl Bridge {
    pub fn connect(
        path: &Path,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, &'static str> {
        let source = std::fs::read_to_string(path).map_err(|_| "无法读取 Bridge 配置")?;
        let configs = config::parse(&source)?;
        let mut bridge = Self::new(Arc::new(wake))?;
        bridge.group_options = configs.custom_chat;
        for config in configs.bridges {
            let endpoint = Sha256::digest(config.url.as_bytes()).into();
            let (stop, commands) = bridge.register(
                config.name.parse().map_err(|_| "连接序号无效")?,
                Some(endpoint),
            );
            let tx = bridge.events.clone();
            bridge.runtime.spawn(async move {
                if ica::run_bridge(stop, &config, tx.clone(), commands)
                    .await
                    .is_err()
                {
                    let _ = tx.send(BridgeEvent::from_protocol(
                        config.name,
                        "fatal",
                        serde_json::Value::Null,
                    ));
                }
            });
        }
        Ok(bridge)
    }

    fn new(wake: Wake) -> Result<Self, &'static str> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|_| "无法启动 Bridge 线程")?;
        let (events, mut rx) = mpsc::unbounded_channel();
        let (tx, incoming) = mpsc::channel(256);
        #[cfg(test)]
        let inject_tx = tx.clone();
        let notify = wake.clone();
        runtime.spawn(async move {
            while let Some(event) = rx.recv().await {
                if tx.send(event).await.is_err() {
                    break;
                }
                notify(); // 必须先入队再唤醒，否则最后一个事件可能停留到下次用户输入。
            }
        });
        Ok(Self {
            group_options: Default::default(),
            sessions: HashMap::new(),
            incoming,
            #[cfg(test)]
            inject_tx,
            events,
            wake,
            next_room: 0,
            next_message: 0,
            next_request: 0,
            media_changed: false,
            loader: Loader::default(),
            refresh_windows: false,
            runtime,
        })
    }

    fn register(
        &mut self,
        account: usize,
        group_endpoint: Option<[u8; 32]>,
    ) -> (crate::StopGetter, mpsc::UnboundedReceiver<IcaCommand>) {
        let (stop, stopped) = oneshot::channel();
        let (tx, commands) = mpsc::unbounded_channel();
        self.sessions.insert(
            account,
            Session {
                handle: BridgeHandle::new(account.to_string(), tx),
                _stop: stop,
                ready: false,
                identity_confirmed: false,
                waiting: Vec::new(),
                user: None,
                group_endpoint,
                redactions: Default::default(),
                rooms: HashMap::new(),
            },
        );
        (stopped, commands)
    }

    #[cfg(test)]
    pub fn simulated(accounts: usize) -> (Self, Vec<mpsc::UnboundedReceiver<IcaCommand>>) {
        let mut bridge = Self::new(Arc::new(|| {})).unwrap();
        let commands = (1..=accounts)
            .map(|account| bridge.register(account, None).1)
            .collect();
        (bridge, commands)
    }

    #[cfg(test)]
    pub fn inject(&self, event: BridgeEvent) {
        self.inject_tx.try_send(event).expect("测试事件队列已满");
    }

    /// 仅当已显示的媒体可能失效时才要求重新检查图窗和缩略图。
    pub fn poll(
        &mut self,
        rooms: &mut Vec<Room>,
        selected: &mut usize,
        status: &mut String,
        groups: &mut Groups,
    ) -> bool {
        self.refresh_windows = false;
        for _ in 0..128 {
            let Ok(event) = self.incoming.try_recv() else {
                break;
            };
            self.apply(event, rooms, selected, status, groups);
        }
        if !self.incoming.is_empty() {
            (self.wake)();
        }
        self.media_changed |= self.loader.poll(rooms);
        std::mem::take(&mut self.media_changed)
    }

    pub fn load_picture(&mut self, room: &mut Room, message_id: u64, index: usize) -> Outcome {
        let (handle, _, _) = target(&mut self.sessions, room)?;
        if !room
            .messages
            .iter()
            .any(|m| m.id == message_id && !m.system)
        {
            return Err("图片已失效");
        }
        self.loader.request(
            &self.runtime,
            handle.clone(),
            self.wake.clone(),
            room,
            message_id,
            index,
        )
    }

    pub fn fetch(&mut self, room: &mut Room, older: bool) -> Outcome {
        let (handle, remote, state) = target(&mut self.sessions, room)?;
        if room.loading || (!older && state.snapshot) || (older && !room.has_older) {
            return Ok(());
        }
        let mut command = IcaCommand::FetchMessages(remote);
        if older
            && state.snapshot
            && let Some(first) = room.messages.first()
        {
            command = IcaCommand::FetchOlderMessages {
                room_id: remote,
                before_time: first.timestamp_ms,
                before_id: first.remote_id.clone(),
            };
            // 原始分页接口只在 ACK 到达时通知 UI。请求编号避免迟到的超时清空新请求。
            self.next_request += 1;
            let request = self.next_request;
            let key = handle.bridge_key().to_owned();
            let events = self.events.clone();
            self.runtime.spawn(async move {
                tokio::time::sleep(Duration::from_secs(11)).await;
                let _ = events.send(BridgeEvent::from_protocol(
                    key,
                    "commandFailed",
                    serde_json::json!({
                        "kind": "olderTimeout", "roomId": remote, "request": request
                    }),
                ));
            });
            state.request = Some(request);
        }
        handle
            .send(command)
            .map_err(|_| "连接已关闭，无法加载消息")?;
        room.loading = true;
        Ok(())
    }

    pub fn send(&mut self, room: &Room, message: &Message) -> Outcome {
        // 发送只接受当前连接上确认的登录身份，避免断线重连后沿用旧账号的草稿。
        if !self
            .sessions
            .get(&room.account)
            .is_some_and(|s| s.identity_confirmed)
        {
            return Err("尚未确认登录账号，消息未提交");
        }
        let (handle, remote, state) = target(&mut self.sessions, room)?;
        let command = messages::command(room, remote, message)?;
        handle.send(command).map_err(|_| "连接已关闭，消息未提交")?;
        state.pending = Some(if state.pending.is_none() {
            Pending::Single {
                text: message.text.clone(),
                images: message.images.clone(),
                reply_id: room.reply.as_ref().map(|r| r.id),
            }
        } else {
            Pending::Ambiguous
        });
        Ok(())
    }
}

fn target<'a>(
    sessions: &'a mut HashMap<usize, Session>,
    room: &Room,
) -> Result<(&'a BridgeHandle, i64, &'a mut Conversation), &'static str> {
    let session = sessions
        .get_mut(&room.account)
        .filter(|s| s.ready && s.identity_confirmed)
        .ok_or("账号未连接")?;
    let (&remote, state) = session
        .rooms
        .iter_mut()
        .find(|(_, s)| s.local_id == room.id)
        .ok_or("会话已失效")?;
    Ok((&session.handle, remote, state))
}
