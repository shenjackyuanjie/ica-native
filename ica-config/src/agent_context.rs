//! Agent 聊天上下文服务的持久化配置与白名单规则。
//!
//! 仅保存配置模型与校验规则；HTTP 服务与 GUI 侧读取逻辑位于根包的可执行模块。

use serde::{Deserialize, Serialize};
/// 读取目标：一个 bridge 中的一个会话。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// Bridge 标识。
    pub bridge: String,
    /// 会话 ID（私聊为对方 QQ，群聊为负群号）。
    pub room_id: i64,
}

/// Agent 上下文服务配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentContextConfig {
    /// 是否启用服务。
    pub enabled: bool,
    /// 监听端口（仅本机）。
    pub port: u16,
    /// 鉴权 Token；启用时必填，且不得与 Noticer Token 复用。
    pub auth_token: String,
    /// 已打开会话白名单。
    pub allowlist: Vec<Target>,
}
/// 默认关闭，监听 10021，空白名单。
impl Default for AgentContextConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 10021,
            auth_token: String::new(),
            allowlist: Vec::new(),
        }
    }
}
impl AgentContextConfig {
    /// 校验配置：端口非零；启用时 Token 必须为非空可见 ASCII；
    /// 白名单条目必须指定 Bridge 与非零会话 ID。
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.port != 0, "Agent 上下文端口不能为 0");
        if self.enabled {
            anyhow::ensure!(
                !self.auth_token.is_empty()
                    && self.auth_token.bytes().all(|b| (33..=126).contains(&b)),
                "启用 Agent 上下文时必须配置不含空白的 ASCII Token"
            );
        }
        anyhow::ensure!(
            self.allowlist
                .iter()
                .all(|t| !t.bridge.trim().is_empty() && t.room_id != 0),
            "Agent 白名单必须指定 Bridge 和非零会话 ID"
        );
        Ok(())
    }

    /// 判断目标是否在白名单内。
    pub fn allows(&self, target: &Target) -> bool {
        self.allowlist.contains(target)
    }
}
