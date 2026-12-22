//! 每个 Socket.IO 连接独占协议 Future、命令接收端和回调队列。
//! 旧版 run_bridge 内建重连会继续监听旧命令队列；这里在断开边界结束它，
//! 下一次握手使用全新通道。外部持有的旧句柄和迟到的旧 ACK 随之失效。

#[cfg(test)]
#[path = "tests/transport.rs"]
mod tests;

use crate::bridge::gateway::Gateway;
use crate::bridge::{BridgeEvent, BridgeHandle, IcaCommand, Session, config::Connection};
use crate::ica::{self, BridgeEventKind as Event};
use ica_core::{BRIDGE_STABLE_AFTER, BridgeConfig, wait_bridge_retry};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

type Events = mpsc::UnboundedSender<BridgeEvent>;
type Handles = mpsc::UnboundedSender<BridgeHandle>;

impl Session {
    // 与每次发布句柄一一对应的是 socketConnecting，不是服务鉴权成功事件。
    // 只有随后通过 onlineData 身份门禁，UI 才能取到这个新句柄发送命令。
    pub fn rotate(&mut self, account: usize, gateway: &Gateway) {
        if let Some(queue) = &mut self.rotations
            && let Ok(handle) = queue.try_recv()
        {
            self.handle = handle;
        }
        // 新代际句柄同步发布到共享网关；旧句柄随旧代际任务结束而失效。
        gateway.install_handle(account, self.handle.clone());
    }
}

pub async fn supervise(
    config: Connection,
    stop: crate::StopGetter,
    events: Events,
    handles: Handles,
) {
    // CPUI 配置保留展示名等界面字段，协议层只接收连接所需字段。
    let transport = BridgeConfig {
        name: config.name,
        url: config.url,
        private_key: config.private_key,
        enable: config.enable,
        allow_protocol_mismatch: config.allow_protocol_mismatch,
    };
    supervise_with(
        &transport.name,
        stop,
        events,
        handles,
        |rx, tx, commands| ica::run_bridge(rx, &transport, tx, commands),
    )
    .await;
}

async fn supervise_with<F: Future<Output = anyhow::Result<()>>>(
    key: &str,
    mut stop: crate::StopGetter,
    events: Events,
    handles: Handles,
    mut run: impl FnMut(crate::StopGetter, Events, mpsc::UnboundedReceiver<IcaCommand>) -> F,
) {
    let mut attempt = 0;
    let retry_events = Some(events.clone());
    loop {
        // 连接失败和鉴权后断开共用预算。先丢弃本代任务（包括其内部退避），再计时一次。
        match Box::pin(generation(key, &mut stop, &events, &handles, &mut run)).await {
            End::Stop => break,
            End::StableDisconnect => attempt = 0,
            End::Retry => {}
        }
        if !wait_bridge_retry(&retry_events, key, &mut attempt, &mut stop).await {
            break;
        }
    }
    tracing::debug!(bridge = %key, stage = "supervise", "Bridge 连接监督已结束");
}

enum End {
    Stop,
    Retry,
    StableDisconnect,
}

async fn generation<F: Future<Output = anyhow::Result<()>>>(
    key: &str,
    stop: &mut crate::StopGetter,
    events: &Events,
    handles: &Handles,
    run: impl FnOnce(crate::StopGetter, Events, mpsc::UnboundedReceiver<IcaCommand>) -> F,
) -> End {
    let (commands, rx) = mpsc::unbounded_channel();
    let (tx, mut incoming) = mpsc::unbounded_channel();
    let (end, stopped) = oneshot::channel();
    let mut connection = std::pin::pin!(run(stopped, tx, rx));
    let mut published = false;
    let mut authenticated_at = None;
    loop {
        // 与 run_bridge 在同一任务轮询；必须先消费断开通知，再允许协议推进到重连。
        tokio::select! {
            biased;
            _ = &mut *stop => {
                let _ = end.send(());
                return End::Stop;
            }
            Some(event) = incoming.recv() => {
                if matches!(event.kind, Event::SocketConnecting(_)) && !published {
                    if handles.send(BridgeHandle::new(key.to_owned(), commands.clone())).is_err() { return End::Stop; }
                    published = true;
                }
                // 明确的拒绝不是短暂断网。保留失败原因，不让紧随的断开通知重启相同配置。
                let message = match &event.kind {
                    Event::Message(data) => data.get(0).unwrap_or(data).as_str(),
                    _ => None,
                };
                if matches!(event.kind, Event::AuthSucceed(_)) || message == Some("authSucceed") {
                    authenticated_at.get_or_insert_with(Instant::now);
                }
                let rejected = matches!(event.kind, Event::AuthFailed(_)) || message == Some("authFailed");
                let disconnected = matches!(event.kind, Event::SocketDisconnected(_) | Event::SocketConnectFailed(_));
                if events.send(event).is_err() {
                    tracing::debug!(bridge = %key, stage = "supervise", "界面事件接收端已关闭，停止 Bridge 连接");
                    return End::Stop;
                }
                if rejected { return End::Stop; }
                if disconnected {
                    return if authenticated_at.is_some_and(|at| at.elapsed() >= BRIDGE_STABLE_AFTER) {
                        End::StableDisconnect
                    } else {
                        End::Retry
                    };
                }
            }
            result = &mut connection => {
                // 耗尽重试时，最后的状态和任务结束可能在同一次轮询中发生。
                while let Ok(event) = incoming.try_recv() { let _ = events.send(event); }
                if result.is_err() {
                    tracing::error!(bridge = %key, stage = "supervise", category = "runtime_error", "Bridge 运行任务异常结束");
                    let _ = events.send(BridgeEvent::from_protocol(key, "fatal", serde_json::Value::Null));
                }
                return End::Stop;
            }
        }
    }
}
