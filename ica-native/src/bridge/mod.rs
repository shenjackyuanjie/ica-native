//! 桌面 UI 只持有命令句柄和事件接收端；仅联网模式读取配置和创建运行时。

pub mod config;
mod events;
pub mod gateway;
pub mod messages;
pub mod noticer;
pub mod outbox;
pub mod patch;
#[cfg(test)]
mod tests;
mod transport;

use self::gateway::Gateway;
use self::noticer::{NoticerHandle, NoticerStats};
use crate::chat::groups::Groups;
use crate::ica::{BridgeEvent, BridgeHandle, IcaCommand};
use crate::media::{Loader, Request};
use crate::model::Room;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::Duration,
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot},
};

type Wake = Arc<dyn Fn() + Send + Sync>;
type Outcome = Result<(), &'static str>;
const MAX_RAW_EVENTS: usize = 512;
const MAX_EVENT_LOG: usize = 80;

/// 状态窗口展示的一条收发事件；摘要已在记录时脱敏并截断。
#[derive(Clone)]
pub struct EventRecord {
    pub at: String,
    pub incoming: bool,
    pub account: usize,
    pub generation: u64,
    pub event: String,
    pub summary: String,
}

impl EventRecord {
    pub fn visible_to(&self, account: usize, generation: u64) -> bool {
        self.account == account && self.generation == generation
    }
}

/// 旁路和镜像按 Socket 接收顺序消费，补丁只解析一次。
pub enum Delivery {
    Event(BridgeEvent),
    Renewal(Box<patch::Renewal>),
}

pub struct Bridge {
    pub lang: Option<String>,
    /// 同步自已保存偏好的「切换会话时自动获取历史」；默认开启以兼容旧行为。
    pub fetch_history_on_open: bool,
    pub avatars: crate::media::avatars::Avatars,
    pub updates: Vec<Update>,
    raw_events: VecDeque<(usize, i64, Delivery)>,
    sessions: HashMap<usize, Session>,
    incoming: mpsc::Receiver<BridgeEvent>,
    #[cfg(test)]
    inject_tx: mpsc::Sender<BridgeEvent>,
    events: mpsc::UnboundedSender<BridgeEvent>,
    wake: Wake,
    next_room: i64,
    next_message: u64,
    next_request: u64,
    /// 首选账号尚未加载时自动选中的临时房间；用户手动切走后清空，避免后续抢占选择。
    startup_selection: Option<i64>,
    media_changed: bool,
    loader: Loader,
    pub refresh_windows: bool,
    event_log: RefCell<VecDeque<EventRecord>>,
    /// 跨任务共享的账号状态、房间目录与当前代际发送句柄。
    pub gateway: Arc<Gateway>,
    /// 进程内 Noticer 服务句柄；未启用或配置错误时为 Disabled/InvalidConfig。
    pub noticer: NoticerHandle,
    runtime: Option<Runtime>,
}

pub enum Update {
    Event(usize, BridgeEvent),
    Incoming(usize, i64),
    Reset(usize, bool),
}

struct Session {
    label: String,
    connection: &'static str,
    handle: BridgeHandle,
    rotations: Option<mpsc::UnboundedReceiver<BridgeHandle>>,
    _stop: oneshot::Sender<()>,
    ready: bool,
    identity_confirmed: bool,
    waiting: Vec<BridgeEvent>,
    user: Option<i64>,
    http_url: Option<String>,
    version: Option<String>,
    system_info: SystemInfo,
    changes: crate::app::storage::Changes,
    protocol: Option<String>,
    capabilities: crate::ica::event::Capabilities,
    generation: u64,
    // 仅真实连接持有，确认身份后消费一次；内存测试永不接触用户目录。
    group_endpoint: Option<[u8; 32]>,
    // 撤回通知可能早于历史页到达。只保留各账号的屏蔽键，不留原文。
    redactions: messages::Redactions,
    // 协议 roomId 只在该连接内部有意义，不可直接用作 UI 键。
    rooms: HashMap<i64, Conversation>,
}

/// 从现有 onlineData 中提取可公开显示的字段；运行环境只保留操作系统名，不存放主机名。
#[derive(Default)]
pub struct SystemInfo {
    version: Option<String>,
    pub platform: Option<String>,
    pub rss: Option<String>,
    pub heap: Option<String>,
    pub load: Option<String>,
    pub server_node: Option<String>,
    pub clients: Option<u16>,
}

impl SystemInfo {
    fn from_wire(text: &str) -> Self {
        fn safe_text(value: &str) -> Option<String> {
            let value = value.trim();
            (value.len() <= 80 && !value.is_empty() && !value.chars().any(char::is_control))
                .then(|| value.to_owned())
        }

        fn memory(value: &str) -> Option<String> {
            let number = value.strip_suffix("MB")?;
            (number.len() <= 16
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && number.parse::<f64>().is_ok())
            .then(|| value.to_owned())
        }

        let mut info = Self::default();
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("icalingua-bridge-oicq ") {
                info.version = version_label(value).map(str::to_owned);
            } else if let Some(value) = line.strip_prefix("Running on ") {
                // Bridge 会把主机名和内核版本拼在这一行；只显示第一个操作系统字段，
                // 避免把服务端主机标识带入空白页或日志。
                info.platform = value.split_whitespace().next().and_then(safe_text);
            } else if let Some(value) = line.strip_prefix("Resident Set Size ") {
                info.rss = memory(value);
            } else if let Some(value) = line.strip_prefix("Heap used ") {
                info.heap = memory(value);
            } else if let Some(value) = line.strip_prefix("Load ") {
                info.load = safe_text(value);
            } else if let Some(value) = line.strip_prefix("Server Node ") {
                info.server_node = safe_text(value);
            } else if let Some(value) = line.strip_suffix(" clients connected") {
                info.clients = value.trim().parse().ok();
            }
        }
        info
    }
}

fn version_label(value: &str) -> Option<&str> {
    let version = value.strip_prefix('v').unwrap_or(value);
    let (major, rest) = version.split_once('.')?;
    (!major.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && value.len() <= 40
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+')))
    .then_some(value)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum LatestFetch {
    Full,
    Compact(u64),
}

#[derive(Default)]
struct Conversation {
    local_id: i64,
    snapshot: bool,
    request: Option<u64>,
    // 仅跟踪当前连接代际内已派发的首屏，断开时转为该会话的自动拉取保护。
    fetching_latest: Option<LatestFetch>,
    latest_auto_paused: bool,
    // 固定 20 条的整页可能撑断 Socket，按会话记住下一次上翻的安全步长。
    older_limit: Option<u8>,
    pending: outbox::Outbox,
}

impl Bridge {
    /// OpenHarmony 壳使用的单连接入口。
    ///
    /// 桌面端从完整配置文件启动，多账号和 Noticer 由 `connect_loaded` 统一处理；
    /// 壳工程只注入一条连接参数，但仍走同一套事件归并、历史拉取和消息模型。
    #[cfg(target_env = "ohos")]
    pub fn connect_single(
        config: ica_core::BridgeConfig,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, &'static str> {
        let mut bridge = Self::new(Arc::new(wake))?;
        let endpoint = Sha256::digest(config.url.as_bytes()).into();
        let connection = config::Connection {
            name: "1".to_owned(),
            key: "ohos".to_owned(),
            label: config.name.clone(),
            url: config.url,
            private_key: config.private_key,
            enable: config.enable,
            allow_protocol_mismatch: config.allow_protocol_mismatch,
        };
        let (stop, _) = bridge.register(1, Some(endpoint));
        let (handles, rotations) = mpsc::unbounded_channel();
        let session = bridge.sessions.get_mut(&1).expect("连接刚刚注册");
        session.label = connection.label.clone();
        session.http_url = Some(if let Some(rest) = connection.url.strip_prefix("ws://") {
            format!("http://{rest}")
        } else if let Some(rest) = connection.url.strip_prefix("wss://") {
            format!("https://{rest}")
        } else {
            connection.url.clone()
        });
        session.rotations = Some(rotations);
        bridge.gateway.set_key(1, connection.key.clone());
        bridge
            .runtime
            .as_ref()
            .expect("Bridge runtime 已关闭")
            .spawn(transport::supervise(
                connection,
                stop,
                bridge.events.clone(),
                handles,
            ));
        Ok(bridge)
    }

    /// 用已经完整解析并校验的配置建立连接；配置源文本与共享存储由调用方保留。
    pub fn connect_loaded(
        loaded: &config::Loaded,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, &'static str> {
        let mut bridge = Self::new(Arc::new(wake))?;
        bridge.lang = loaded.cfg.lang.clone();
        for mut config in loaded.bridges.clone() {
            let endpoint = Sha256::digest(config.url.as_bytes()).into();
            let account = config.name.parse().map_err(|_| "连接序号无效")?;
            let http_base = if let Some(rest) = config.url.strip_prefix("ws://") {
                format!("http://{rest}")
            } else if let Some(rest) = config.url.strip_prefix("wss://") {
                format!("https://{rest}")
            } else {
                config.url.clone()
            };
            let (stop, _) = bridge.register(account, Some(endpoint));
            let (handles, rotations) = mpsc::unbounded_channel();
            let session = bridge.sessions.get_mut(&account).expect("连接刚刚注册");
            session.label = std::mem::take(&mut config.label);
            session.http_url = Some(http_base);
            session.rotations = Some(rotations);
            bridge.gateway.set_key(account, config.key.clone());
            bridge
                .runtime
                .as_ref()
                .expect("Bridge runtime已关闭")
                .spawn(transport::supervise(
                    config,
                    stop,
                    bridge.events.clone(),
                    handles,
                ));
        }
        // Noticer 在账号 runtime 建立后尝试启动；错误只记录状态与日志，不影响连接。
        bridge.reload_noticer(&loaded.cfg);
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
            lang: None,
            fetch_history_on_open: true,
            avatars: crate::media::avatars::Avatars::default(),
            updates: Vec::new(),
            raw_events: VecDeque::new(),
            sessions: HashMap::new(),
            incoming,
            #[cfg(test)]
            inject_tx,
            events,
            wake,
            next_room: 0,
            next_message: 0,
            next_request: 0,
            startup_selection: None,
            media_changed: false,
            loader: Loader::chat(),
            refresh_windows: false,
            event_log: RefCell::new(VecDeque::new()),
            gateway: Gateway::new(),
            noticer: NoticerHandle::default(),
            runtime: Some(runtime),
        })
    }

    fn register(
        &mut self,
        account: usize,
        group_endpoint: Option<[u8; 32]>,
    ) -> (crate::StopGetter, mpsc::UnboundedReceiver<IcaCommand>) {
        let (stop, stopped) = oneshot::channel();
        let (tx, commands) = mpsc::unbounded_channel();
        let handle = BridgeHandle::new(account.to_string(), tx);
        // 网关初始持有占位句柄；真正的连接在 SocketConnecting 轮换时替换它。
        self.gateway.register(account, account.to_string());
        self.gateway.install_handle(account, handle.clone());
        self.sessions.insert(
            account,
            Session {
                label: String::new(),
                connection: "正在连接…",
                handle,
                rotations: None,
                _stop: stop,
                ready: false,
                identity_confirmed: false,
                waiting: Vec::new(),
                user: None,
                http_url: None,
                version: None,
                system_info: SystemInfo::default(),
                changes: Default::default(),
                protocol: None,
                capabilities: Default::default(),
                generation: 0,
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

    /// 界面测试只排除当前会话的只读预取，不依赖首帧请求顺序，也不吞掉意外发送。
    ///
    /// # Panics
    /// 收到其他会话的预取或任何非预取命令时，立即令测试失败。
    #[cfg(test)]
    pub fn drain_room_prefetch(rx: &mut mpsc::UnboundedReceiver<IcaCommand>, room: i64) {
        while let Ok(command) = rx.try_recv() {
            match command {
                IcaCommand::FetchGroupInfo { .. } => {}
                IcaCommand::FetchGroupMembers { room_id } | IcaCommand::FetchMessages(room_id) => {
                    assert_eq!(room_id, room, "预取了其他会话");
                }
                _ => panic!("会话预取期间出现非预取命令"),
            }
        }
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
            let account = event.bridge_key.parse::<usize>().unwrap_or_default();
            self.record_event(account, true, event.name(), event.payload());
            self.apply(event, rooms, selected, status, groups);
        }
        if !self.incoming.is_empty() {
            (self.wake)();
        }
        // 只在图片完成时核对原图，避免每个空闲 UI 帧扫描聊天历史。
        if self.loader.poll(rooms) {
            self.media_changed = true;
            for room in rooms.iter().filter(|r| !r.messages.is_empty()) {
                if let Some(state) = self
                    .sessions
                    .get_mut(&room.account)
                    .and_then(|s| s.rooms.get_mut(&room.remote_id))
                    .filter(|state| state.local_id == room.id)
                {
                    state.pending.verify(room);
                }
            }
        }
        std::mem::take(&mut self.media_changed)
    }

    fn session(&self, account: usize) -> Option<&Session> {
        self.sessions
            .get(&account)
            .filter(|s| s.ready && s.identity_confirmed)
    }

    pub fn account_label(&self, account: usize) -> String {
        let Some(session) = self.sessions.get(&account) else {
            return String::new();
        };
        match (session.label.as_str(), session.user) {
            ("", Some(id)) => format!("QQ {id}"),
            (name, Some(id)) if name != id.to_string() => format!("{name} · {id}"),
            (name, _) => name.to_owned(),
        }
    }

    /// 顶栏只显示配置的名称，不用 QQ 号码代替空名称。
    pub fn account_display_name(&self, account: usize) -> Option<&str> {
        let session = self.sessions.get(&account)?;
        let name = session.label.trim();
        (!name.is_empty() && !session.user.is_some_and(|uin| name.parse() == Ok(uin)))
            .then_some(name)
    }

    pub fn connection(&self, account: usize) -> &'static str {
        self.sessions
            .get(&account)
            .map_or("未连接", |s| s.connection)
    }

    /// 判断当前连接是否已经进入需要用户介入的失败状态。
    ///
    /// 短暂断网仍会由监督任务自动重试；达到重试上限或运行任务结束后，必须允许用户
    /// 通过界面重新创建一代 Bridge，不能让聊天页停在没有后续操作的状态。
    pub fn needs_reconnect(&self, account: usize) -> bool {
        matches!(
            self.connection(account),
            "连接中断，等待重新连接"
                | "重连已达上限，请检查服务并重新启动"
                | "连接不可用，请检查服务及配置"
                | "认证失败，请检查 Bridge 配置"
        )
    }

    pub fn for_each_change(
        &mut self,
        mut f: impl FnMut(usize, i64, &mut crate::app::storage::Changes),
    ) {
        for (&account, session) in &mut self.sessions {
            if session.ready
                && session.identity_confirmed
                && let Some(uin) = session.user
            {
                f(account, uin, &mut session.changes);
            }
        }
    }

    pub fn capabilities(&self, account: usize) -> crate::ica::event::Capabilities {
        self.session(account).map_or_default(|s| s.capabilities)
    }

    pub fn account_uid(&self, account: usize) -> Option<i64> {
        self.session(account)?.user
    }

    /// 仅用于等待原登录恢复，不代表当前身份，不能用于显示或派发命令。
    pub fn disconnected_uid(&self, account: usize) -> Option<i64> {
        self.sessions
            .get(&account)
            .filter(|session| !session.ready || !session.identity_confirmed)?
            .user
    }

    pub fn http_url(&self, account: usize) -> Option<&str> {
        self.session(account)?.http_url.as_deref()
    }

    /// 状态窗口需要的连接地址；不要求已通过身份门禁。
    pub fn address(&self, account: usize) -> Option<&str> {
        self.sessions.get(&account)?.http_url.as_deref()
    }

    /// 没有会话时仍用于空白页显示“正在连接”，不代表该账号已经通过身份门禁。
    pub fn first_session_account(&self) -> Option<usize> {
        self.sessions.keys().min().copied()
    }

    pub fn bridge_version(&self, account: usize) -> Option<&str> {
        self.sessions.get(&account)?.version.as_deref()
    }

    /// 空态只读取当前账号已确认连接的运行时摘要。
    pub fn system_info(&self, account: usize) -> Option<(&SystemInfo, Option<&str>)> {
        let session = self.session(account)?;
        let version = session
            .system_info
            .version
            .as_deref()
            .or_else(|| version_label(self.bridge_version(account)?));
        Some((&session.system_info, version))
    }

    pub fn protocol_version(&self, account: usize) -> Option<&str> {
        self.sessions.get(&account)?.protocol.as_deref()
    }

    pub fn generation(&self, account: usize) -> u64 {
        self.sessions
            .get(&account)
            .map_or(0, |session| session.generation)
    }

    pub fn stage_visibility(&mut self, room: &mut Room, id: &str, reveal: bool) {
        if let Some(session) = self.sessions.get_mut(&room.account) {
            session.redactions.stage(room.remote_id, id, reveal);
            self.media_changed |= session.redactions.apply(room.remote_id, room);
        }
    }

    pub fn finish_visibility(&mut self, room: &mut Room, id: &str, commit: bool) -> Option<bool> {
        let session = self.sessions.get_mut(&room.account)?;
        let reveal = session.redactions.finish(room.remote_id, id, commit)?;
        self.media_changed |= session.redactions.apply(room.remote_id, room);
        Some(reveal)
    }

    /// 把已手动显示的撤回消息恢复为撤回占位，不发送 hideMessage。
    pub fn restore_recalled(&mut self, room: &mut Room, id: &str) -> bool {
        let Some(session) = self.sessions.get_mut(&room.account) else {
            return false;
        };
        if !session.redactions.restore_recalled(room.remote_id, id) {
            return false;
        }
        self.media_changed |= session.redactions.apply(room.remote_id, room);
        true
    }

    pub fn take_visibility(&mut self) -> Vec<(usize, Option<i64>, String, bool)> {
        let mut updates = Vec::new();
        for (&account, session) in &mut self.sessions {
            for (room, id) in std::mem::take(&mut session.redactions.changed) {
                let blocked = session
                    .redactions
                    .reason(room.unwrap_or_default(), &id)
                    .is_some();
                updates.push((account, room, id, blocked));
            }
        }
        updates
    }

    pub fn take_media_change(&mut self) -> bool {
        std::mem::take(&mut self.media_changed)
    }

    pub fn redactions(&self, account: usize) -> Option<&messages::Redactions> {
        Some(&self.sessions.get(&account)?.redactions)
    }

    /// Noticer 当前运行状态；用于界面状态行与测试观察。
    pub fn noticer_status(&self) -> crate::bridge::noticer::NoticerStatus {
        self.noticer.status()
    }

    /// 使用当前 Bridge 的运行时与账号映射，在后台应用新的 Noticer 配置。
    pub fn reload_noticer(&mut self, cfg: &ica_config::IcaCfg) {
        self.noticer
            .reload(self.runtime.as_ref(), cfg, Arc::clone(&self.gateway));
    }

    pub fn noticer_stats(&self, account: usize) -> NoticerStats {
        self.noticer.stats(account)
    }

    /// 仅按生效的命名房间入队一条固定通知；成功不代表已发送。
    pub fn test_noticer(
        &self,
        account: usize,
        alias: &str,
        room_id: i64,
    ) -> Result<(), &'static str> {
        self.noticer.test_send(account, alias, room_id)
    }

    /// 用户主动切换或整理会话后，启动阶段不再用首选账号覆盖当前选择。
    pub fn end_startup_selection(&mut self) {
        self.startup_selection = None;
    }

    /// 退出时先取消普通图片和头像任务，再用短超时关闭 Bridge 运行时。
    pub fn shutdown(&mut self) {
        self.loader.abort_all();
        self.avatars.set_enabled(false);
        self.noticer.stop();
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_millis(100));
        }
    }

    /// 测试专用：在模拟 Bridge 的 runtime 上按给定配置启动进程内 Noticer。
    #[cfg(test)]
    pub fn start_noticer_for_test(
        &mut self,
        cfg: &ica_config::IcaCfg,
        connections: &[config::Connection],
    ) {
        for connection in connections {
            if let Ok(account) = connection.name.parse() {
                self.gateway.set_key(account, connection.key.clone());
            }
        }
        self.reload_noticer(cfg);
    }

    /// 记录一条收发事件；摘要脱敏后只保留最近 MAX_EVENT_LOG 条。
    pub fn record_event(
        &self,
        account: usize,
        incoming: bool,
        event: &str,
        payload: &serde_json::Value,
    ) {
        let record = EventRecord {
            at: chrono::Local::now().format("%H:%M:%S").to_string(),
            incoming,
            account,
            generation: self.generation(account),
            event: event.to_owned(),
            summary: if matches!(event, "setAllRooms" | "setMessages" | "appendOlderMessages") {
                format!(
                    "{event} · {} 条",
                    crate::app::socket::payload_count(payload)
                )
            } else {
                crate::app::socket::summarize_event(event, payload)
            },
        };
        let mut log = self.event_log.borrow_mut();
        if log.len() >= MAX_EVENT_LOG {
            log.pop_front();
        }
        log.push_back(record);
    }

    /// 高级 Socket API 面板发出请求前调用；普通业务命令不进入这里。
    pub fn record_outgoing_event(&self, account: usize, event: &str, payload: &serde_json::Value) {
        self.record_event(account, false, event, payload);
    }

    /// 状态窗口只取当前账号当前连接代际；旧账号/重连前记录保留但不可见。
    pub fn recent_events(&self, account: usize) -> Vec<EventRecord> {
        let generation = self.generation(account);
        self.events_for(account, generation)
    }

    pub fn events_for(&self, account: usize, generation: u64) -> Vec<EventRecord> {
        self.event_log
            .borrow()
            .iter()
            .filter(|record| record.visible_to(account, generation))
            .cloned()
            .collect()
    }

    pub fn accounts(&self) -> Vec<usize> {
        let mut accounts: Vec<_> = self
            .sessions
            .keys()
            .copied()
            .filter(|id| self.session(*id).is_some())
            .collect();
        accounts.sort_unstable();
        accounts
    }

    pub fn can_dispatch(&self, room: &Room) -> bool {
        self.session(room.account)
            .and_then(|s| s.rooms.get(&room.remote_id))
            .is_some_and(|state| state.local_id == room.id)
    }

    pub fn dispatch_account(&self, account: usize, command: IcaCommand) -> Outcome {
        self.session(account)
            .ok_or("登录身份尚未确认")?
            .handle
            .send(command)
            .map_err(|_| "连接已关闭，操作未提交")
    }

    pub fn drain_raw_events(&mut self) -> Vec<(usize, i64, Delivery)> {
        self.raw_events.drain(..).collect()
    }

    fn push_raw_event(&mut self, account: usize, uin: i64, event: Delivery) {
        if self.raw_events.len() >= MAX_RAW_EVENTS {
            self.raw_events.pop_front();
        }
        self.raw_events.push_back((account, uin, event));
    }

    pub fn local_room_id(
        &mut self,
        account: usize,
        remote_id: i64,
        slot: usize,
        mirror: &mut crate::app::storage::RoomMirror,
    ) -> Result<i64, &'static str> {
        let session = self
            .sessions
            .get_mut(&account)
            .filter(|s| s.ready && s.identity_confirmed)
            .ok_or("账号未连接")?;
        let id = session
            .rooms
            .entry(remote_id)
            .or_insert_with(|| {
                self.next_room += 1;
                Conversation {
                    local_id: self.next_room,
                    ..Default::default()
                }
            })
            .local_id;
        mirror.bind(&session.changes, id, slot);
        Ok(id)
    }

    /// 通讯录中的联系人可能还没有本地会话，仍必须属于已确认的登录账号。
    pub fn avatar(&self, account: usize, remote: i64, group: bool) -> Option<cpui::Bitmap> {
        self.session(account)?;
        self.runtime.as_ref()?;
        self.avatars.get(self.wake.clone(), account, remote, group)
    }

    pub fn owns_room(&self, account: usize, local: i64, remote: i64) -> bool {
        self.session(account)
            .and_then(|s| s.rooms.get(&remote))
            .is_some_and(|room| room.local_id == local)
    }

    pub fn remember_removed(
        &mut self,
        account: usize,
        room: Option<i64>,
        ids: &[String],
        rooms: &mut [Room],
    ) {
        if let Some(session) = self.sessions.get_mut(&account) {
            session.redactions.remove(room, ids);
            for target in rooms
                .iter_mut()
                .filter(|r| r.account == account && room.is_none_or(|remote| remote == r.remote_id))
            {
                if target.snapshot.is_some() {
                    events::invalidate_summary(target);
                }
                session.redactions.apply(target.remote_id, target);
            }
            self.media_changed = true;
        }
    }

    pub fn redacted(&self, account: usize, room: i64, id: &str) -> bool {
        self.session(account)
            .is_none_or(|s| s.redactions.reason(room, id).is_some())
    }

    pub fn load_detached_picture(
        &mut self,
        loader: &mut Loader,
        room: &mut Room,
        request: Request,
    ) -> Outcome {
        let owner = self.account_uid(room.account);
        let (handle, remote, _) = target(&mut self.sessions, room)?;
        if room.remote_id != remote {
            return Err("会话已失效");
        }
        loader.request(
            self.runtime.as_ref().ok_or("Bridge runtime已关闭")?,
            handle.clone(),
            owner,
            self.wake.clone(),
            room,
            request,
        )
    }

    pub fn publish_large_images(&mut self, rooms: &mut [Room], reading: ica_config::cpui::Reading) {
        let sessions = &self.sessions;
        self.media_changed |= self
            .loader
            .publish_archives(rooms, reading, |account| sessions.get(&account)?.user);
    }

    pub fn load_picture(&mut self, room: &mut Room, request: Request) -> Outcome {
        self.load_scoped_picture(room, request, crate::media::LoadPolicy::Legacy, false)
    }

    /// 应用普通聊天图片的并发偏好；其它窗口持有的 Loader 不共享此限制。
    pub fn set_chat_image_concurrency(&mut self, concurrency: i64) {
        self.loader.set_chat_concurrency(concurrency);
    }

    pub fn load_repeat_picture(
        &mut self,
        room: &mut Room,
        request: Request,
        limit: u64,
    ) -> Outcome {
        self.load_scoped_picture(
            room,
            request,
            crate::media::LoadPolicy::Repeat { limit },
            false,
        )
    }

    pub fn load_picture_with_limit(
        &mut self,
        room: &mut Room,
        request: Request,
        reading: Option<ica_config::cpui::Reading>,
        manual_file_refresh: bool,
    ) -> Outcome {
        if let Some(reading) = reading {
            self.loader
                .set_chat_concurrency(reading.chat_image_concurrency);
        }
        let policy = reading.map_or(crate::media::LoadPolicy::Legacy, |reading| {
            crate::media::LoadPolicy::Chat {
                limit: reading.chat_image_limit_bytes(),
                archive: reading.archive_large_chat_images,
            }
        });
        self.load_scoped_picture(room, request, policy, manual_file_refresh)
    }

    pub fn force_picture_preview(&mut self, room: &mut Room, request: Request) -> Outcome {
        self.load_scoped_picture(room, request, crate::media::LoadPolicy::ForcePreview, true)
    }

    fn load_scoped_picture(
        &mut self,
        room: &mut Room,
        request: Request,
        policy: crate::media::LoadPolicy,
        manual_file_refresh: bool,
    ) -> Outcome {
        let owner = self.account_uid(room.account);
        let (handle, _, _) = target(&mut self.sessions, room)?;
        self.loader.request_with_scope(
            self.runtime.as_ref().ok_or("Bridge runtime已关闭")?,
            handle.clone(),
            crate::media::LoadScope {
                owner,
                policy,
                manual_file_refresh,
            },
            self.wake.clone(),
            room,
            request,
        )
    }

    pub fn save_chat_original(
        &mut self,
        room: &mut Room,
        source: crate::media::Remote,
        directory: std::path::PathBuf,
        limit: u64,
    ) -> Result<crate::media::original_save::Job, &'static str> {
        let uid = self.account_uid(room.account).ok_or("账号未确认")?;
        let cached_key = source.archive_key(uid, room.remote_id);
        let (handle, remote, _) = target(&mut self.sessions, room)?;
        if room.remote_id != remote || handle.bridge_key() != room.account.to_string() {
            return Err("会话已失效");
        }
        Ok(crate::media::original_save::spawn(
            self.runtime.as_ref().ok_or("Bridge runtime已关闭")?,
            handle.clone(),
            source,
            directory,
            limit,
            self.wake.clone(),
            cached_key,
        ))
    }

    pub fn fetch(&mut self, room: &mut Room, older: bool) -> Outcome {
        self.fetch_history(room, older, false)
    }

    pub fn latest_history_paused(&self, room: &Room) -> bool {
        self.conversation(room)
            .is_some_and(|state| state.latest_auto_paused)
    }

    pub fn can_fetch_older_history(&self, room: &Room) -> bool {
        self.conversation(room)
            .is_none_or(|state| !state.latest_auto_paused || state.snapshot)
    }

    fn conversation(&self, room: &Room) -> Option<&Conversation> {
        self.sessions
            .get(&room.account)
            .and_then(|session| session.rooms.get(&room.remote_id))
            .filter(|state| state.local_id == room.id)
    }

    pub fn retry_latest_history(&mut self, room: &mut Room) -> Outcome {
        self.fetch_history(room, false, true)
    }

    fn fetch_history(&mut self, room: &mut Room, older: bool, retry_latest: bool) -> Outcome {
        let started = std::time::Instant::now();
        let (handle, remote, state) = target(&mut self.sessions, room)?;
        if room.loading || (older && !room.has_older) {
            return Ok(());
        }
        let command = if retry_latest {
            if !state.latest_auto_paused {
                return Ok(());
            }
            self.next_request += 1;
            IcaCommand::FetchRecentCompact {
                room_id: remote,
                request_id: self.next_request,
            }
        } else if older
            && state.snapshot
            && let Some(first) = room.messages.first()
        {
            self.next_request += 1;
            if let Some(count) = state.older_limit {
                IcaCommand::FetchOlderCompact {
                    room_id: remote,
                    before_id: first.remote_id.clone(),
                    count,
                    request_id: self.next_request,
                }
            } else {
                IcaCommand::FetchOlderMessages {
                    room_id: remote,
                    before_time: first.timestamp_ms,
                    before_id: first.remote_id.clone(),
                }
            }
        } else {
            // 空房间也可能已收到空页确认，或在首屏请求途中断线。上翻不能绕过暂停保护。
            if state.latest_auto_paused || (!older && state.snapshot) {
                return Ok(());
            }
            IcaCommand::FetchMessages(remote)
        };
        let paginating = matches!(
            command,
            IcaCommand::FetchOlderMessages { .. } | IcaCommand::FetchOlderCompact { .. }
        );
        let runtime = self.runtime.as_ref().ok_or("Bridge runtime已关闭")?;
        handle
            .send(command)
            .map_err(|_| "连接已关闭，无法加载消息")?;
        tracing::debug!(
            account = room.account,
            room = room.remote_id,
            older,
            retry_latest,
            older_limit = ?state.older_limit,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "历史消息请求已发送"
        );
        // 只为已进入命令通道的分页登记超时；旧超时不能清空新请求。
        if paginating {
            let request = self.next_request;
            let key = handle.bridge_key().to_owned();
            let events = self.events.clone();
            runtime.spawn(async move {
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
        } else {
            state.fetching_latest = Some(if retry_latest {
                LatestFetch::Compact(self.next_request)
            } else {
                LatestFetch::Full
            });
        }
        room.loading = true;
        Ok(())
    }

    /// 合并 fetchMessagesAround 返回的上下文分段；带账号、房间与遮蔽墓碑校验。
    pub fn merge_around(
        &mut self,
        rooms: &mut [Room],
        account: usize,
        local_room_id: i64,
        remote_room: i64,
        page: Vec<crate::ica::types::message::Message>,
    ) -> bool {
        let Some(session) = self.sessions.get_mut(&account) else {
            return false;
        };
        let Some(room) = rooms.iter_mut().find(|room| {
            room.account == account && room.id == local_room_id && room.remote_id == remote_room
        }) else {
            return false;
        };
        let mut changed = false;
        for message in &page {
            changed |= session.redactions.record(remote_room, message);
        }
        if changed {
            self.media_changed |= session.redactions.apply(remote_room, room);
        }
        let mine = session.user;
        messages::merge_around(
            room,
            page,
            mine,
            &mut self.next_message,
            remote_room,
            &session.redactions,
        )
    }

    /// 借 Bridge 运行时安排一次延时唤醒，让后台任务到点也能推进应用 update。
    pub fn wake_after(&self, delay: Duration, waker: cpui::Waker) {
        let Some(runtime) = self.runtime.as_ref() else {
            return;
        };
        runtime.spawn(async move {
            tokio::time::sleep(delay).await;
            waker.wake();
        });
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
