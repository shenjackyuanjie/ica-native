//! ica 协议客户端核心库：与 Icalingua Bridge 之间的 Socket.IO 主连接。
//!
//! 每个启用的 Bridge 由宿主运行一个 `run_bridge` 任务，职责是：
//! - 按 `ws://` / `wss://` 连接 Bridge，注册协议事件回调，把服务端事件转成 `BridgeEvent`
//!   通过 unbounded channel 发回 GUI 主线程；
//! - 从另一个 unbounded channel 接收 GUI 侧产生的 `IcaCommand`，交给 `handler` 分发执行；
//! - 维护"连接 -> 断线 -> 退避等待 -> 重连"的外层循环，重连次数用尽后通知 GUI 并退出。
//!
//! 关键设计：
//! - 主连接只承载协议事件。鉴权在 `requireAuth` 回调里用 ed25519 私钥对服务端下发的
//!   `auth_key` 签名完成，私钥在注册回调时就与当前 bridge 绑定，多 bridge 不会串 key；
//! - 文件管理（fileMgr）不复用主连接，而是另建一次性 socket，见 `file_manager`；
//! - 未知协议事件不静默丢弃：`on_any` 兜底会打一条日志，便于排查 Bridge 升级后
//!   客户端"无响应"的兼容问题；确实不消费的事件则显式列入忽略清单；
//! - 重连只由主循环调度，断开回调只负责发送内部控制信号，避免多处同时决定重连。

#[cfg(test)]
#[path = "tests/bridge_connection.rs"]
mod bridge_connection_tests;
#[cfg(test)]
#[path = "tests/socketio_fixture.rs"]
mod socketio_fixture;

pub mod ack;
pub mod client;
mod command;
pub mod event;
mod file_manager;
mod handler;
pub mod http;
mod send_lane;
pub mod types;
pub mod wav;

pub use command::{
    BridgeHandle, GROUP_BAN_MAX_DURATION, ICA_PROTOCOL_VERSION, IcaCommand, NoticerImage,
    NoticerSendPayload, SearchCursor, SearchRequest,
};
use command::{
    ConnectionSignal, MAX_RECONNECT_ATTEMPTS, emit_ui_event, payload_to_json, reconnect_delay,
};
pub use event::{BridgeEvent, BridgeEventKind};
use futures_util::future::BoxFuture;
use rust_socketio::asynchronous::{Client, ClientBuilder};
use rust_socketio::{Event, Payload, TransportType};
use serde_json::Value as JsonValue;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// 一次性「停止通知」接收端。
///
/// 调用方持有 `oneshot::Sender<()>`，需要停机时发送或直接 drop，
/// 都会让本接收端立即返回，从而结束 `run_bridge` 的连接与重连循环。
pub type StopGetter = tokio::sync::oneshot::Receiver<()>;

const NAMESPACE_TIMEOUT: Duration = Duration::from_secs(15);
// Bridge 最多给主连接 30 秒完成应用鉴权；这一阶段独立于命名空间确认。
const BRIDGE_AUTH_TIMEOUT: Duration = Duration::from_secs(30);
// 握手后立即断开不是稳定恢复，不能每次把重连退避清回 1 秒。
pub const BRIDGE_STABLE_AFTER: Duration = Duration::from_secs(10);
// 历史 ACK 可能同时携带 file 和 files 两份内嵌图片，单帧和整条消息仍须有界。
const BRIDGE_WEBSOCKET_RECEIVE_BYTES: usize = 128 << 20;

struct MainConnection {
    client: Arc<Client>,
    send_task: tokio::task::JoinHandle<()>,
    closed: bool,
}

impl MainConnection {
    async fn close(&mut self) {
        self.send_task.abort();
        let _ = self.client.disconnect().await;
        self.closed = true;
    }
}

impl Drop for MainConnection {
    fn drop(&mut self) {
        self.send_task.abort();
        // CPUI 可能先结束旧代际的 Future，不能把 fork 仍持有的驱动留在后台。
        if !self.closed
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let client = Arc::clone(&self.client);
            runtime.spawn(async move {
                let _ = client.disconnect().await;
            });
        }
    }
}

pub async fn wait_bridge_retry(
    event_tx: &Option<UnboundedSender<BridgeEvent>>,
    bridge_key: &str,
    attempt: &mut usize,
    stop: &mut StopGetter,
) -> bool {
    *attempt += 1;
    if *attempt > MAX_RECONNECT_ATTEMPTS {
        tracing::warn!(
            bridge = %bridge_key,
            socket = "main",
            stage = "reconnect",
            attempts = MAX_RECONNECT_ATTEMPTS,
            "Bridge 重连次数已用尽，停止重试"
        );
        emit_ui_event(
            event_tx,
            bridge_key,
            "socketReconnectExhausted",
            json!({
                "message": format!("连接重试已达到上限({})，停止重试", MAX_RECONNECT_ATTEMPTS),
            }),
        );
        return false;
    }
    let delay = reconnect_delay(*attempt);
    tracing::debug!(
        bridge = %bridge_key,
        socket = "main",
        stage = "reconnect",
        attempt = *attempt,
        max_attempts = MAX_RECONNECT_ATTEMPTS,
        delay_seconds = delay.as_secs(),
        "已安排 Bridge 重连退避"
    );
    emit_ui_event(
        event_tx,
        bridge_key,
        "socketRetryScheduled",
        json!({
            "message": format!("{} 秒后进行第 {}/{} 次重连", delay.as_secs(), *attempt, MAX_RECONNECT_ATTEMPTS),
        }),
    );
    tokio::select! {
        biased;
        _ = stop => false,
        _ = tokio::time::sleep(delay) => true,
    }
}

/// 建立 Bridge 连接所需的最小配置。
///
/// 由宿主从各自的配置类型转换而来，协议层不依赖任何宿主的全局配置模块。
#[derive(Debug, Clone)]
pub struct BridgeConfig {
    /// 多 bridge 场景下的连接标识；为空时 `run_bridge` 回退为 URL。
    pub name: String,
    /// Socket.IO 服务器地址。
    pub url: String,
    /// Socket.IO 鉴权使用的 Ed25519 私钥（十六进制）。
    pub private_key: String,
    /// 是否启用该 bridge；未启用时 `run_bridge` 直接返回。
    pub enable: bool,
    /// 允许连接协议版本与客户端预期不一致的 Bridge。
    pub allow_protocol_mismatch: bool,
}

const REQUIRE_AUTH: &str = "requireAuth";
const AUTH_SUCCEED: &str = "authSucceed";
const AUTH_FAILED: &str = "authFailed";
const MESSAGE: &str = "message";

/// 有专用回调且也会进入 `on_any` 的事件；`Event::Close` 只触发生命周期回调。
const SPECIAL_SOCKET_EVENTS: &[&str] = &[REQUIRE_AUTH, AUTH_SUCCEED, AUTH_FAILED, MESSAGE];

/// 原样转发给 GUI 的主连接事件；回调注册与 `on_any` 共用这份表。
const FORWARDED_SOCKET_EVENTS: &[&str] = &[
    "onlineData",
    "addMessage",
    "deleteMessage",
    "removeMessages",
    "hideMessage",
    "revealMessage",
    "setAllRooms",
    "setAllChatGroups",
    "setMessages",
    "handleRequest",
    "sendAddRequest",
    "updateRoom",
    "syncRead",
    "renewMessage",
    "renewMessageURL",
    "setOnline",
    "setOffline",
    "setShutUp",
    "messageSuccess",
    "messageError",
    "addMessageText",
    "notifyMessage",
    "closeLoading",
    "notifyError",
    "dbUpgradeProgress",
    "requestSetup",
    "fatal",
    "login-verify",
    "login-qrcodeLogin",
    "login-smsCodeVerify",
    "login-error",
    "login-slider",
];

/// Bridge 会向 GUI 客户端广播、但当前原生客户端不消费的事件。
///
/// 这些事件参考 `ica-bot` 的 `any_event` 忽略列表维护：它们不是兼容性未知事件，
/// 因此不应触发兜底日志。`notify` 是 Bridge 为远端 Electron 客户端准备的桌面通知
/// 请求；原生端根据 `addMessage`、`updateRoom` 等事件自行决定是否生成桌面通知。
const IGNORED_SOCKET_EVENTS: &[&str] = &[
    "disconnect",   // 同名自定义事件保持静默，不代表 Socket.IO 连接已断开
    "authRequired", // 旧版 Bridge 的认证请求
    "login",        // Milky adapter 的额外登录成功通知
    "notify",       // 远端 Electron 客户端的桌面通知请求
];

/// 启动 socketio client，并把服务端事件用 unbounded channel 发回 GUI 主线程。
///
/// 该函数会一直运行到收到停止信号、重连次数耗尽或 bridge 未启用时返回：
/// - `stop_alrm`：停止信号（oneshot receiver 的别名 `StopGetter`），触发后主动断开连接并返回；
/// - `bridge_cfg`：当前 bridge 的配置（包含 url、private_key 与协议版本容错开关）；
/// - `event_tx`：类型化 bridge 事件发送端，所有协议事件与连接状态变化都经它回传 GUI；
/// - `command_rx`：GUI 侧命令接收端，收到的每条 `IcaCommand` 在此循环内被处理。
///
/// 返回 `Ok(())` 表示正常结束（未启用、收到停止信号或重连耗尽）；只有内部错误才会返回 `Err`。
pub async fn run_bridge(
    stop_alrm: StopGetter,
    bridge_cfg: &BridgeConfig,
    event_tx: UnboundedSender<BridgeEvent>,
    mut command_rx: UnboundedReceiver<IcaCommand>,
) -> anyhow::Result<()> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    // 未启用的 bridge 直接返回，避免为一个不会连接的配置占用任务与 channel。
    if !bridge_cfg.enable {
        return Ok(());
    }
    // 包装成 Option 是为了和 emit_ui_event 的签名对齐：channel 尚未建立时只打日志。
    let event_tx = Some(event_tx);

    // 这里的值都固定绑定到当前 bridge，后面注册回调时直接捕获它们。
    // bridge_key 作为多 bridge 场景下的连接标识，配置里没写名字时退回用 url。
    let bridge_key = if bridge_cfg.name.is_empty() {
        bridge_cfg.url.clone()
    } else {
        bridge_cfg.name.clone()
    };
    // Bridge 的 HTTP API 与 socket 同源同端口，只是把 ws/wss 换成 http/https，
    // 大 payload 发送（含 base64 图片）会走这个地址，见 handler::http_send。
    let http_api_url = {
        if let Some(rest) = bridge_cfg.url.strip_prefix("ws://") {
            format!("http://{}", rest)
        } else if let Some(rest) = bridge_cfg.url.strip_prefix("wss://") {
            format!("https://{}", rest)
        } else {
            bridge_cfg.url.clone()
        }
    };
    let private_key = bridge_cfg.private_key.clone();
    let http_clients = http::BridgeHttpClients::new().map_err(anyhow::Error::msg)?;
    let mut stop_alrm = stop_alrm;
    let mut reconnect_attempt = 0_usize;

    // 外层循环负责“连接 -> 断线/失败 -> 等待 -> 重连”。
    'connect: loop {
        let connect_event = if reconnect_attempt == 0 {
            "socketConnecting"
        } else {
            "socketReconnecting"
        };
        emit_ui_event(
            &event_tx,
            &bridge_key,
            connect_event,
            json!({
                "attempt": reconnect_attempt,
                "maxAttempts": MAX_RECONNECT_ATTEMPTS,
            }),
        );

        let start_connect_time = std::time::Instant::now();
        // 连接与鉴权的控制信号交由同一主循环处理。
        let (connection_signal_tx, mut connection_signal_rx) =
            tokio::sync::mpsc::unbounded_channel::<ConnectionSignal>();

        let mut builder = ClientBuilder::new(bridge_cfg.url.clone())
            .max_websocket_receive_bytes(BRIDGE_WEBSOCKET_RECEIVE_BYTES);
        // OpenHarmony 设备上的 WebSocket 握手由系统网络栈接管，部分版本会在
        // 明文 HTTP Bridge 上返回笼统的 EngineIO 错误；轮询仍走同一 Socket.IO
        // 协议，先完成鉴权和事件验证。桌面端继续使用 WebSocket。
        #[cfg(target_env = "ohos")]
        {
            builder = builder.transport_type(TransportType::Polling);
        }
        #[cfg(not(target_env = "ohos"))]
        {
            builder = builder.transport_type(TransportType::Websocket);
        }

        {
            // 鉴权回调在注册时就和当前 bridge 的私钥绑死，避免串 key。
            let sign_callback = client::sign_callback(
                bridge_key.clone(),
                private_key.clone(),
                bridge_cfg.allow_protocol_mismatch,
                event_tx.clone(),
                connection_signal_tx.clone(),
            );
            let bridge_id = bridge_key.clone();
            let tx = event_tx.clone();
            builder = builder.on(
                REQUIRE_AUTH,
                move |payload: Payload, client: Client| -> BoxFuture<'static, ()> {
                    let bridge_id = bridge_id.clone();
                    let tx = tx.clone();
                    let sign_future = sign_callback(payload, client);
                    Box::pin(async move {
                        emit_ui_event(&tx, &bridge_id, REQUIRE_AUTH, JsonValue::Null);
                        sign_future.await;
                    })
                },
            );
        }
        {
            // 断开回调只负责通知主循环“这条连接已经断了”，
            // 真正的 UI 状态更新和重连调度由主循环统一处理。
            // Socket.IO 的断开是库生命周期事件 `Event::Close`（`"close"`），不是自定义事件
            // `"disconnect"`；库内的自动重连由主循环取代，所以一并关掉。
            let signal_tx = connection_signal_tx.clone();
            builder = builder.on(
                Event::Close,
                move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                    let signal_tx = signal_tx.clone();
                    let source = match payload_to_json(&payload).get(0).and_then(JsonValue::as_str)
                    {
                        Some("io server disconnect") => "server_namespace",
                        Some("transport close") => "transport_close",
                        _ => "unknown",
                    };
                    Box::pin(async move {
                        let _ = signal_tx.send(ConnectionSignal::Disconnected { source });
                    })
                },
            );
        }

        {
            // 兜底回调：`on_any` 会收到所有 Message/Custom 事件（含已注册专用回调的），
            // 这里只对没有专用回调的未知事件打一条 info 日志，便于排查 Bridge 新增事件后
            // 客户端静默无响应的兼容问题。
            let bridge_id = bridge_key.clone();
            builder = builder.on_any(
                move |event: Event, _payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                    let bridge_id = bridge_id.clone();
                    Box::pin(async move {
                        let event_name = event.as_str();
                        if FORWARDED_SOCKET_EVENTS.contains(&event_name)
                            || SPECIAL_SOCKET_EVENTS.contains(&event_name)
                            || IGNORED_SOCKET_EVENTS.contains(&event_name)
                        {
                            return;
                        }
                        tracing::info!(
                            bridge = %bridge_id,
                            socket = "main",
                            event = %event_name,
                            "收到未处理的 Socket.IO 事件"
                        );
                    })
                },
            );
        }

        builder = builder.on(AUTH_SUCCEED, {
            let signal_tx = connection_signal_tx.clone();
            let tx = event_tx.clone();
            let bridge_id = bridge_key.clone();
            move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                let signal_tx = signal_tx.clone();
                let tx = tx.clone();
                let bridge_id = bridge_id.clone();
                Box::pin(async move {
                    let _ = signal_tx.send(ConnectionSignal::Authenticated);
                    emit_ui_event(&tx, &bridge_id, AUTH_SUCCEED, payload_to_json(&payload));
                })
            }
        });
        builder = builder.on(AUTH_FAILED, {
            let signal_tx = connection_signal_tx.clone();
            move |payload, _| {
                let _ = signal_tx.send(ConnectionSignal::AuthRejected {
                    event: AUTH_FAILED,
                    payload: payload_to_json(&payload),
                });
                Box::pin(async {})
            }
        });
        builder = builder.on(MESSAGE, {
            let signal_tx = connection_signal_tx;
            let tx = event_tx.clone();
            let bridge_id = bridge_key.clone();
            move |payload, _| {
                let payload = payload_to_json(&payload);
                match payload.get(0).and_then(JsonValue::as_str) {
                    Some(AUTH_FAILED) => {
                        let _ = signal_tx.send(ConnectionSignal::AuthRejected {
                            event: MESSAGE,
                            payload,
                        });
                    }
                    Some(AUTH_SUCCEED) => {
                        let _ = signal_tx.send(ConnectionSignal::Authenticated);
                        emit_ui_event(&tx, &bridge_id, MESSAGE, payload);
                    }
                    _ => emit_ui_event(&tx, &bridge_id, MESSAGE, payload),
                }
                Box::pin(async {})
            }
        });

        // 普通事件统一转成 GUI 侧能消费的 JSON 包。
        for &event_name in FORWARDED_SOCKET_EVENTS {
            let bridge_id = bridge_key.clone();
            let tx = event_tx.clone();
            builder = builder.on(
                event_name,
                move |payload: Payload, _client: Client| -> BoxFuture<'static, ()> {
                    let bridge_id = bridge_id.clone();
                    let tx = tx.clone();
                    Box::pin(async move {
                        let payload_json = payload_to_json(&payload);
                        emit_ui_event(&tx, &bridge_id, event_name, payload_json);
                    })
                },
            );
        }

        let connecting = builder
            .reconnect(false)
            .reconnect_on_disconnect(false)
            .connect_confirmed(NAMESPACE_TIMEOUT);
        let connected = tokio::select! {
            biased;
            _ = &mut stop_alrm => return Ok(()),
            result = connecting => result,
        };
        let client = match connected {
            Ok(client) => {
                tracing::info!(
                    bridge = %bridge_key,
                    socket = "main",
                    stage = "namespace_connect",
                    elapsed = ?start_connect_time.elapsed(),
                    "Socket.IO 命名空间已确认"
                );
                emit_ui_event(&event_tx, &bridge_key, "socketConnected", JsonValue::Null);
                client
            }
            Err(error) => {
                let (message, category): (String, &'static str) = match error {
                    rust_socketio::Error::NamespaceRejected(_) => {
                        ("Socket.IO 命名空间被拒绝".into(), "namespace_rejected")
                    }
                    rust_socketio::Error::NamespaceTimeout => (
                        "等待 Socket.IO 命名空间确认超时".into(),
                        "namespace_timeout",
                    ),
                    rust_socketio::Error::IncompleteResponseFromEngineIo(inner) => {
                        (inner.to_string(), "transport_error")
                    }
                    error => (error.to_string(), "transport_error"),
                };
                tracing::warn!(
                    bridge = %bridge_key,
                    socket = "main",
                    stage = "namespace_connect",
                    category,
                    elapsed_ms = start_connect_time.elapsed().as_millis() as u64,
                    "Socket.IO 连接失败"
                );
                emit_ui_event(
                    &event_tx,
                    &bridge_key,
                    "socketConnectFailed",
                    json!({ "message": message }),
                );
                if wait_bridge_retry(
                    &event_tx,
                    &bridge_key,
                    &mut reconnect_attempt,
                    &mut stop_alrm,
                )
                .await
                {
                    continue 'connect;
                }
                return Ok(());
            }
        };

        // 每个连接代际一条有序发送任务；主循环在应用鉴权通过前不投递业务命令。
        let client = Arc::new(client);
        let (send_tx, send_rx) = tokio::sync::mpsc::channel(send_lane::SEND_LANE_CAPACITY);
        let send_task = tokio::spawn(send_lane::run(
            send_rx,
            Arc::clone(&client),
            event_tx.clone(),
            bridge_key.clone(),
            bridge_cfg.url.clone(),
            http_api_url.clone(),
            http_clients.clone(),
        ));
        let mut connection = MainConnection {
            client,
            send_task,
            closed: false,
        };
        let mut authenticated_at = None::<tokio::time::Instant>;
        let auth_deadline = tokio::time::sleep(BRIDGE_AUTH_TIMEOUT);
        tokio::pin!(auth_deadline);

        let reason = loop {
            tokio::select! {
                biased;
                _ = &mut stop_alrm => {
                    connection.close().await;
                    emit_ui_event(&event_tx, &bridge_key, "socketDisconnected", JsonValue::Null);
                    return Ok(());
                }
                signal = connection_signal_rx.recv() => match signal {
                    Some(ConnectionSignal::Authenticated) => {
                        if authenticated_at.is_none() {
                            tracing::info!(
                                bridge = %bridge_key,
                                socket = "main",
                                stage = "application_auth",
                                "Bridge 应用鉴权通过"
                            );
                            authenticated_at = Some(tokio::time::Instant::now());
                        }
                    }
                    Some(ConnectionSignal::AuthRejected { event, payload }) => {
                        tracing::warn!(
                            bridge = %bridge_key,
                            socket = "main",
                            stage = "application_auth",
                            category = "rejected",
                            signal = event,
                            "Bridge 拒绝应用鉴权"
                        );
                        connection.close().await;
                        emit_ui_event(&event_tx, &bridge_key, event, payload);
                        return Ok(());
                    }
                    disconnected @ (Some(ConnectionSignal::Disconnected { .. }) | None) => {
                        let source = match disconnected {
                            Some(ConnectionSignal::Disconnected { source }) => source,
                            _ => "signal_closed",
                        };
                        let category = if authenticated_at.is_some() {
                            "disconnected"
                        } else {
                            "closed_before_auth"
                        };
                        tracing::warn!(
                            bridge = %bridge_key,
                            socket = "main",
                            stage = "connection",
                            category,
                            source,
                            "Bridge 主连接已断开"
                        );
                        break "连接已断开";
                    }
                },
                _ = &mut auth_deadline, if authenticated_at.is_none() => {
                    tracing::warn!(
                        bridge = %bridge_key,
                        socket = "main",
                        stage = "application_auth",
                        category = "timeout",
                        timeout_seconds = BRIDGE_AUTH_TIMEOUT.as_secs(),
                        "Bridge 应用鉴权超时"
                    );
                    break "Bridge 应用鉴权超时";
                }
                Some(command) = command_rx.recv(), if authenticated_at.is_some() => {
                    if send_lane::is_send_command(&command) {
                        send_lane::try_submit(&send_tx, command, &event_tx, &bridge_key);
                    } else {
                        handler::handle_command(
                            command,
                            &connection.client,
                            &event_tx,
                            &bridge_key,
                            &bridge_cfg.url,
                            &http_api_url,
                            &http_clients,
                        )
                        .await;
                    }
                }
            }
        };
        // 先停止旧代发送和驱动，再通知可能立即接管重连的 CPUI；不重放旧代命令。
        connection.close().await;
        drop(send_tx);
        if authenticated_at.is_some_and(|at| at.elapsed() >= BRIDGE_STABLE_AFTER) {
            reconnect_attempt = 0;
        }
        let event = if authenticated_at.is_some() {
            "socketDisconnected"
        } else {
            "socketConnectFailed"
        };
        emit_ui_event(&event_tx, &bridge_key, event, json!({ "message": reason }));
        // 未通过应用鉴权的失败沿用原来的预算，不会让 CPUI 重建外层监督并清零。
        if !wait_bridge_retry(
            &event_tx,
            &bridge_key,
            &mut reconnect_attempt,
            &mut stop_alrm,
        )
        .await
        {
            return Ok(());
        }
    }
}
