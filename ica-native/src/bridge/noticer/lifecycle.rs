//! Noticer 服务代际、重载与内部状态快照。

use super::send::{TargetRoute, next_request_id};
use super::{
    Gateway, NoticerSendPayload, ParsedSend, ServiceState, Target, check_target, run_service,
};
use crate::bridge::config::Connection;
use ica_config::IcaCfg;
use ica_config::noticer::NoticerBridgeConfig;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};
use tokio::runtime::Runtime;
use tokio::sync::{Mutex, watch};

/// 配置、端口或任务错误只影响 Noticer，不阻断主程序。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NoticerStatus {
    #[default]
    Disabled,
    InvalidConfig(String),
    Starting,
    Running {
        host: String,
        port: u16,
    },
    Failed(String),
}

/// 当前服务代际内单账号的投递统计；未参与服务的账号返回空快照。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoticerStats {
    pub ready: bool,
    pub queued: usize,
    pub pending_asks: usize,
    pub sent: usize,
    pub failed: usize,
    /// 只公开固定错误类别，不携带底层错误、消息或配置内容。
    pub last_error: Option<String>,
}

#[derive(Default)]
pub struct ServiceView {
    pub status: RwLock<NoticerStatus>,
    pub state: OnceLock<ServiceState>,
}

pub type AccountConfig = HashMap<usize, NoticerBridgeConfig>;

/// 每个 Bridge 只有一个 Noticer 代际可以持有监听、连接和 worker。
#[derive(Default)]
pub struct NoticerHandle {
    serial: Arc<Mutex<()>>,
    view: Arc<ServiceView>,
    stop: Option<watch::Sender<bool>>,
}

impl Drop for NoticerHandle {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send_replace(true);
        }
    }
}

impl NoticerHandle {
    pub fn status(&self) -> NoticerStatus {
        self.view
            .status
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// 同步撤销旧代接单权限；监听和后台任务在运行时上退出。
    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send_replace(true);
        }
        self.view = Arc::default();
    }

    pub fn reload(&mut self, runtime: Option<&Runtime>, cfg: &IcaCfg, gateway: Arc<Gateway>) {
        self.configure(runtime, cfg, Arc::clone(&gateway), |key| {
            gateway.account_for_key(key)
        });
    }

    fn configure(
        &mut self,
        runtime: Option<&Runtime>,
        cfg: &IcaCfg,
        gateway: Arc<Gateway>,
        account_for_key: impl Fn(&str) -> Option<usize>,
    ) {
        self.stop();
        if !cfg.noticer.enabled {
            return;
        }
        let Some(runtime) = runtime else {
            set_status(
                &self.view.status,
                NoticerStatus::Failed("Bridge 运行时已关闭".into()),
            );
            return;
        };
        let accounts = match account_configs(cfg, account_for_key) {
            Ok(accounts) => accounts,
            Err(message) => {
                tracing::warn!(error = %message, "Noticer 配置校验失败，服务未启动");
                set_status(&self.view.status, NoticerStatus::InvalidConfig(message));
                return;
            }
        };
        let (stop, cancelled) = watch::channel(false);
        self.stop = Some(stop.clone());
        let serial = Arc::clone(&self.serial);
        let view = Arc::clone(&self.view);
        let config = cfg.noticer.clone();
        set_status(&view.status, NoticerStatus::Starting);
        runtime.spawn(async move {
            let _generation = serial.lock().await;
            // 快速切换时跳过所有已经被取代的启动任务。
            if !*cancelled.borrow() {
                run_service(config, accounts, gateway, view, stop).await;
            }
        });
    }

    fn running(&self) -> Option<&ServiceState> {
        if !matches!(self.status(), NoticerStatus::Running { .. }) {
            return None;
        }
        self.view.state.get()
    }

    #[must_use]
    pub fn stats(&self, account: usize) -> NoticerStats {
        let Some(state) = self.running() else {
            return NoticerStats::default();
        };
        let Some(runtime) = state.accounts.get(&account) else {
            return NoticerStats::default();
        };
        let mut stats = runtime.dispatcher.stats();
        stats.ready &= state.gateway.ready(account);
        stats.pending_asks = state.asks.pending_count(account);
        stats
    }

    /// 以当前生效的命名房间提交固定测试文本，不绕过队列与账号门槛。
    ///
    /// # Errors
    /// 服务或账号未就绪、房间已变化或队列不可用时拒绝入队。
    pub fn test_send(&self, account: usize, alias: &str, room_id: i64) -> Result<(), &'static str> {
        let state = self.running().ok_or("Noticer 未运行")?;
        let runtime = state.accounts.get(&account).ok_or("账号未启用 Noticer")?;
        if runtime
            .rooms
            .get(alias)
            .is_none_or(|room| room.room_id != room_id)
        {
            return Err("命名房间与已生效配置不一致");
        }
        check_target(state, runtime, room_id).map_err(|error| match error.code {
            "client_not_ready" => "账号尚未就绪",
            _ => "命名房间不在已同步目录中",
        })?;
        let parsed = ParsedSend {
            target: Target {
                room_id,
                route: TargetRoute::Named(alias.to_owned()),
            },
            payload: NoticerSendPayload {
                room_id,
                content: "Noticer 测试通知".to_owned(),
                images: Vec::new(),
                as_sticker: false,
            },
            image_bytes: 0,
        };
        let job = Arc::new(super::SendJob::new(
            next_request_id(),
            account,
            parsed,
            None,
        ));
        state
            .enqueue(runtime, job)
            .map_err(|_| "Noticer 队列暂不可用")
    }
}

pub fn set_status(status: &RwLock<NoticerStatus>, next: NoticerStatus) {
    *status
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = next;
}

fn account_configs(
    cfg: &IcaCfg,
    account_for_key: impl Fn(&str) -> Option<usize>,
) -> Result<AccountConfig, String> {
    cfg.noticer
        .validate(&cfg.bridges)
        .map_err(|error| error.to_string())?;
    let mut accounts = HashMap::new();
    for bridge in cfg.bridges.iter().filter(|bridge| bridge.enable) {
        let Some(token) = bridge.noticer.effective_token() else {
            continue;
        };
        let account = account_for_key(bridge.key())
            .ok_or("Noticer 账号未在当前 Bridge 注册，请重新连接 Bridge")?;
        let config = NoticerBridgeConfig {
            token: token.to_owned(),
            ..bridge.noticer.clone()
        };
        if accounts.insert(account, config).is_some() {
            return Err("Noticer 账号映射重复".to_owned());
        }
    }
    Ok(accounts)
}

/// 用给定的启用连接映射开始一个 Noticer 实例。
pub fn start(
    runtime: &Runtime,
    cfg: &IcaCfg,
    connections: &[Connection],
    gateway: Arc<Gateway>,
) -> NoticerHandle {
    let mut handle = NoticerHandle::default();
    handle.configure(Some(runtime), cfg, gateway, |key| {
        connections
            .iter()
            .find(|connection| connection.enable && connection.key == key)?
            .name
            .parse()
            .ok()
    });
    handle
}
