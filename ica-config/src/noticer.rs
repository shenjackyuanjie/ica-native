//! Noticer 配置模型、校验与安全硬上限。
//!
//! 硬上限同时约束配置校验与运行时 HTTP 服务；配置模型与校验随 `ica-config` 保留，
//! CPUI 的进程内 Noticer 服务复用同一组常量与校验规则。
//!
//! 新一轮设计按账号隔离：令牌挂在启用中的 `[[bridges]]` 条目下，令牌即账号；
//! 房间表也挂在该账号下，无法跨账号按房间名或 room_id 路由。全局 `[noticer]`
//! 只保留开关、监听地址、队列/超时/图片/幂等限额等与服务实例共享的参数。

#[cfg(test)]
mod tests;

use crate::IcaBridge;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;

/// 请求体大小硬上限（512MB）；配置值超过它会被 `NoticerConfig::validate` 拒绝。
pub const HARD_MAX_BODY_SIZE: usize = 512 * 1024 * 1024;
/// 单张图片大小硬上限（64MB）。
pub const HARD_MAX_IMAGE_SIZE: usize = 64 * 1024 * 1024;
/// 单次请求图片数量硬上限。
pub const HARD_MAX_IMAGE_COUNT: usize = 32;
/// 单次请求图片总大小硬上限（512MB）。
pub const HARD_MAX_TOTAL_IMAGE_SIZE: usize = 512 * 1024 * 1024;
/// 队列中待发送图片的字节总量硬上限（1GB）；超出后新请求直接返回 503。
pub const HARD_MAX_QUEUED_IMAGE_BYTES: usize = 1024 * 1024 * 1024;
/// 待发送队列容量硬上限（按任务个数计）。
pub const HARD_MAX_QUEUE_CAPACITY: usize = 4096;
/// 单次发送超时硬上限（秒）。
pub const HARD_MAX_SEND_TIMEOUT_SECONDS: f64 = 300.0;
/// 发送重试次数硬上限。
pub const HARD_MAX_RETRY_ATTEMPTS: usize = 16;
/// 重试间隔硬上限（秒）。
pub const HARD_MAX_RETRY_DELAY_SECONDS: f64 = 30.0;
/// 幂等记录存活时间硬上限（秒，24 小时）。
pub const HARD_MAX_IDEMPOTENCY_TTL_SECONDS: u64 = 24 * 60 * 60;
/// 幂等记录条数硬上限。
pub const HARD_MAX_IDEMPOTENCY_ENTRIES: usize = 65536;
/// 账号 Bearer 令牌最大长度（字符数）；超长令牌在加载配置时即被拒绝。
pub const HARD_MAX_TOKEN_LENGTH: usize = 1024;

/// Noticer 默认监听地址：仅回环，避免未配令牌时暴露到局域网。
fn noticer_host_default() -> String {
    "127.0.0.1".to_string()
}

/// Noticer 默认监听端口。
fn noticer_port_default() -> u16 {
    10020
}

/// 每个账号的待发送队列容量默认值（按任务个数计）。
fn noticer_queue_capacity_default() -> usize {
    256
}

/// 单次发送超时默认值（秒）。
fn noticer_send_timeout_default() -> f64 {
    60.0
}

/// 发送重试次数默认值。
fn noticer_retry_attempts_default() -> usize {
    3
}

/// 重试间隔默认值（秒）。
fn noticer_retry_delay_default() -> f64 {
    1.0
}

/// 请求体大小默认上限（72MB）。
fn noticer_max_body_size_default() -> usize {
    72 * 1024 * 1024
}

/// 单张图片大小默认上限（8MB）。
fn noticer_max_image_size_default() -> usize {
    8 * 1024 * 1024
}

/// 单次请求图片数量默认上限（对齐 QQ 常用多图上限）。
fn noticer_max_image_count_default() -> usize {
    9
}

/// 单次请求图片总大小默认上限（48MB）。
fn noticer_max_total_image_size_default() -> usize {
    48 * 1024 * 1024
}

/// 队列中待发送图片字节总量默认上限（128MB）。
fn noticer_max_queued_image_bytes_default() -> usize {
    128 * 1024 * 1024
}

/// 幂等记录存活时间默认值（秒，10 分钟）。
fn noticer_idempotency_ttl_default() -> u64 {
    10 * 60
}

/// 幂等记录条数默认上限。
fn noticer_idempotency_entries_default() -> usize {
    2048
}

/// 内建 Noticer HTTP 服务的全局配置；令牌与房间按 bridge 配置。
///
/// 各项上限必须同时满足 `validate` 中的区间与硬上限；全局不再保存
/// `auth_token` / `direct_token` / `default_bridge` / 全局 `rooms`：
/// 旧版全局配置不会迁移，旧 TOML 中这些未知字段由 serde 自然忽略。
/// 真正的令牌与房间表位于 `IcaBridge::noticer`（`[bridges.noticer]`）。
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct NoticerConfig {
    /// 是否启用内建 HTTP 服务；为 false 时校验直接放行并忽略所有 Noticer 字段。
    #[serde(default)]
    pub enabled: bool,
    /// 监听地址；非回环地址仍要求至少一个带令牌的启用账号，所有端点均强制 Bearer。
    #[serde(default = "noticer_host_default")]
    pub host: String,
    /// 监听端口。
    #[serde(default = "noticer_port_default")]
    pub port: u16,
    /// 每个账号的待发送队列容量（任务个数）；单账号过载只拒绝该账号请求。
    #[serde(default = "noticer_queue_capacity_default")]
    pub queue_capacity: usize,
    /// 单次发送超时（秒）；超时后结果未知，返回 504 且不自动重发。
    #[serde(default = "noticer_send_timeout_default")]
    pub send_timeout_seconds: f64,
    /// 发送失败时的最大尝试次数（含首次发送）。
    #[serde(default = "noticer_retry_attempts_default")]
    pub retry_attempts: usize,
    /// 重试间隔（秒）；只覆盖明确失败，不覆盖超时结果未知。
    #[serde(default = "noticer_retry_delay_default")]
    pub retry_delay_seconds: f64,
    /// 请求体大小上限（字节）。
    #[serde(default = "noticer_max_body_size_default")]
    pub max_body_size_bytes: usize,
    /// 单张图片大小上限（字节）。
    #[serde(default = "noticer_max_image_size_default")]
    pub max_image_size_bytes: usize,
    /// 单次请求图片数量上限。
    #[serde(default = "noticer_max_image_count_default")]
    pub max_image_count: usize,
    /// 单次请求图片总大小上限（字节）。
    #[serde(default = "noticer_max_total_image_size_default")]
    pub max_total_image_size_bytes: usize,
    /// 队列中待发送图片字节总量上限（字节）。
    #[serde(default = "noticer_max_queued_image_bytes_default")]
    pub max_queued_image_bytes: usize,
    /// 幂等记录存活时间（秒）。
    #[serde(default = "noticer_idempotency_ttl_default")]
    pub idempotency_ttl_seconds: u64,
    /// 幂等记录条数上限。
    #[serde(default = "noticer_idempotency_entries_default")]
    pub idempotency_max_entries: usize,
}

/// `Default` 实现：默认关闭，监听回环 10020，限额取上述默认值。
impl Default for NoticerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: noticer_host_default(),
            port: noticer_port_default(),
            queue_capacity: noticer_queue_capacity_default(),
            send_timeout_seconds: noticer_send_timeout_default(),
            retry_attempts: noticer_retry_attempts_default(),
            retry_delay_seconds: noticer_retry_delay_default(),
            max_body_size_bytes: noticer_max_body_size_default(),
            max_image_size_bytes: noticer_max_image_size_default(),
            max_image_count: noticer_max_image_count_default(),
            max_total_image_size_bytes: noticer_max_total_image_size_default(),
            max_queued_image_bytes: noticer_max_queued_image_bytes_default(),
            idempotency_ttl_seconds: noticer_idempotency_ttl_default(),
            idempotency_max_entries: noticer_idempotency_entries_default(),
        }
    }
}

impl NoticerConfig {
    /// 独立校验 Noticer 配置；未启用时直接放行并忽略所有 Noticer 字段。
    ///
    /// 校验规则：
    /// - 各限额落在 `1..=硬上限` 且层层不小于下级上限（单图 ≤ 多图总量 ≤ 队列总量）；
    /// - 至少一个启用账号配置了令牌；令牌去除首尾空白后非空、不含控制字符、长度受限；
    /// - 令牌在启用账号间唯一，同一令牌不能代表两个账号；
    /// - 配置了房间的启用账号必须同时有令牌；未配令牌且没有房间的账号不参与 Noticer；
    /// - 房间名非空且无首尾空白，`room_id` 非零。
    ///
    /// 校验失败只阻止 Noticer 服务启动并记录脱敏日志，不影响主配置与聊天连接；
    /// 错误文案不包含任何令牌内容。
    pub fn validate(&self, bridges: &[IcaBridge]) -> anyhow::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        anyhow::ensure!(!self.host.trim().is_empty(), "noticer host 不能为空");
        anyhow::ensure!(
            self.queue_capacity > 0 && self.queue_capacity <= HARD_MAX_QUEUE_CAPACITY,
            "noticer queue_capacity 必须在 1..={HARD_MAX_QUEUE_CAPACITY}"
        );
        anyhow::ensure!(
            self.send_timeout_seconds.is_finite()
                && (1.0..=HARD_MAX_SEND_TIMEOUT_SECONDS).contains(&self.send_timeout_seconds),
            "noticer send_timeout_seconds 必须在 1..={HARD_MAX_SEND_TIMEOUT_SECONDS}"
        );
        anyhow::ensure!(
            self.retry_attempts > 0 && self.retry_attempts <= HARD_MAX_RETRY_ATTEMPTS,
            "noticer retry_attempts 必须在 1..={HARD_MAX_RETRY_ATTEMPTS}"
        );
        anyhow::ensure!(
            self.retry_delay_seconds.is_finite()
                && (0.0..=HARD_MAX_RETRY_DELAY_SECONDS).contains(&self.retry_delay_seconds),
            "noticer retry_delay_seconds 必须在 0..={HARD_MAX_RETRY_DELAY_SECONDS}"
        );
        anyhow::ensure!(
            (1..=HARD_MAX_BODY_SIZE).contains(&self.max_body_size_bytes),
            "noticer max_body_size_bytes 必须在 1..={HARD_MAX_BODY_SIZE}"
        );
        anyhow::ensure!(
            (1..=HARD_MAX_IMAGE_SIZE).contains(&self.max_image_size_bytes),
            "noticer max_image_size_bytes 必须在 1..={HARD_MAX_IMAGE_SIZE}"
        );
        anyhow::ensure!(
            (1..=HARD_MAX_IMAGE_COUNT).contains(&self.max_image_count),
            "noticer max_image_count 必须在 1..={HARD_MAX_IMAGE_COUNT}"
        );
        anyhow::ensure!(
            self.max_total_image_size_bytes >= self.max_image_size_bytes
                && self.max_total_image_size_bytes <= HARD_MAX_TOTAL_IMAGE_SIZE,
            "noticer max_total_image_size_bytes 必须不小于单图上限且不超过 {HARD_MAX_TOTAL_IMAGE_SIZE}"
        );
        anyhow::ensure!(
            self.max_queued_image_bytes >= self.max_total_image_size_bytes
                && self.max_queued_image_bytes <= HARD_MAX_QUEUED_IMAGE_BYTES,
            "noticer max_queued_image_bytes 必须不小于多图总上限且不超过 {HARD_MAX_QUEUED_IMAGE_BYTES}"
        );
        anyhow::ensure!(
            (1..=HARD_MAX_IDEMPOTENCY_TTL_SECONDS).contains(&self.idempotency_ttl_seconds),
            "noticer idempotency_ttl_seconds 必须在 1..={HARD_MAX_IDEMPOTENCY_TTL_SECONDS}"
        );
        anyhow::ensure!(
            (1..=HARD_MAX_IDEMPOTENCY_ENTRIES).contains(&self.idempotency_max_entries),
            "noticer idempotency_max_entries 必须在 1..={HARD_MAX_IDEMPOTENCY_ENTRIES}"
        );

        let mut tokens = HashSet::new();
        let mut bridge_keys = HashSet::new();
        let mut participants = 0_usize;
        for (index, bridge) in bridges.iter().filter(|bridge| bridge.enable).enumerate() {
            // 展示名为空时 key 是完整的 Bridge URL；校验错误会记录到日志，只用内部序号。
            let account = index + 1;
            // 稳定账号标识必须唯一，否则 Noticer 无法把令牌可靠地绑定到启用条目。
            anyhow::ensure!(
                bridge_keys.insert(bridge.key()),
                "第 {account} 个启用的 Bridge 标识重复"
            );
            let raw_token = &bridge.noticer.token;
            let token = raw_token.trim();
            let token_configured = !raw_token.is_empty();
            // 房间必须挂在持有令牌的账号下：没有令牌的房间无法鉴权也不可路由。
            if !bridge.noticer.rooms.is_empty() && !token_configured {
                anyhow::bail!("noticer 账号 {account} 配置了房间但未配置 token");
            }
            if token_configured {
                anyhow::ensure!(
                    !token.is_empty()
                        && token.chars().count() <= HARD_MAX_TOKEN_LENGTH
                        && !token.chars().any(char::is_control),
                    "noticer 账号 {account} 的 token 去除首尾空白后不能为空、不能超长或包含控制字符"
                );
                // 去除首尾空白后的令牌必须唯一；停用账号的旧值不参与冲突判断。
                anyhow::ensure!(tokens.insert(token), "noticer token 在多个启用账号间重复");
                participants += 1;
            }
            for (name, room) in &bridge.noticer.rooms {
                anyhow::ensure!(
                    !name.trim().is_empty() && name.trim() == name,
                    "noticer 账号 {account} 的房间名不能为空或包含首尾空白"
                );
                anyhow::ensure!(
                    room.room_id != 0,
                    "noticer 账号 {account} 的房间配置中 room_id 不能为 0"
                );
            }
        }
        anyhow::ensure!(
            participants > 0,
            "启用 noticer 时至少需要为一个启用的 bridge 配置 token"
        );
        Ok(())
    }
}

/// 单个 bridge 的 Noticer 配置：令牌与房间映射。
///
/// 令牌即账号：持有该令牌的请求只能看到并操作本账号的房间与目录；
/// 未配置令牌的账号不参与 Noticer。`Debug` 输出会对令牌脱敏。
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct NoticerBridgeConfig {
    /// 该账号专属 Bearer 令牌；为空表示该账号不参与 Noticer。
    #[serde(default)]
    pub token: String,
    /// 兼容既有账号，缺省允许按会话编号直发。关闭后只允许已配置的房间别名。
    #[serde(default = "direct_default", skip_serializing_if = "direct_is_default")]
    pub allow_direct: bool,
    /// 房间名到房间的定义；房间名即 `/v1/send` 与 `/v1/ask` 的 `room` 字段，
    /// 只在该令牌对应账号内查找。
    #[serde(default)]
    pub rooms: BTreeMap<String, NoticerRoom>,
}

fn direct_default() -> bool {
    true
}

fn direct_is_default(value: &bool) -> bool {
    *value
}

/// `Default` 实现：无令牌、无房间，即默认不参与 Noticer。
impl Default for NoticerBridgeConfig {
    fn default() -> Self {
        Self {
            token: String::new(),
            allow_direct: direct_default(),
            rooms: BTreeMap::new(),
        }
    }
}

impl NoticerBridgeConfig {
    /// 实际用于 Bearer 鉴权的令牌：去除首尾空白后的值；未配置时为 None。
    pub fn effective_token(&self) -> Option<&str> {
        let token = self.token.trim();
        (!token.is_empty()).then_some(token)
    }
}

/// 手写 `Debug`：只输出令牌是否配置，绝不把令牌明文写入日志或调试字符串；
/// 序列化仍按正常 TOML 写出，以便配置文件保存用户自己的设置。
impl fmt::Debug for NoticerBridgeConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoticerBridgeConfig")
            .field(
                "token",
                &if self.token.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("allow_direct", &self.allow_direct)
            .field("rooms", &self.rooms)
            .finish()
    }
}

/// Noticer 中的一个房间：投递到所属账号的哪个会话。
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct NoticerRoom {
    /// 房间（群 / 私聊）ID；0 视为未配置。负数群聊，正数私聊。
    pub room_id: i64,
    /// 可选说明，仅用于 `/status` 与 `/config` 展示。
    #[serde(default)]
    pub description: String,
}
