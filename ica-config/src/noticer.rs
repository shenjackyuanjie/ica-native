//! Noticer 配置模型、校验与安全硬上限。
//!
//! 硬上限同时约束配置校验与未来的运行时 HTTP 服务；配置模型与校验随 `ica-config` 保留，
//! CPUI 当前暂不启动 Noticer 服务，后续实现可在 CPUI 侧继续使用同一组常量。

#[cfg(test)]
mod tests;

use crate::IcaBridge;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::IpAddr;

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
/// Noticer 默认监听地址：仅回环，避免未配令牌时暴露到局域网。
fn noticer_host_default() -> String {
    "127.0.0.1".to_string()
}

/// Noticer 默认监听端口。
fn noticer_port_default() -> u16 {
    10020
}

/// 待发送队列容量默认值（按任务个数计）。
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

/// 内建 Noticer HTTP webhook 服务的持久化配置。
///
/// 各项上限必须同时满足 `validate` 中的区间与 `noticer` 模块的硬上限；
/// 房间表把「名字」映射到具体 bridge + 房间，供 `/v1/send` 按名路由。
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct NoticerConfig {
    /// 是否启用内建 HTTP 服务。
    #[serde(default)]
    pub enabled: bool,
    /// 监听地址；非回环地址必须配置 `auth_token`（见 `validate`）。
    #[serde(default = "noticer_host_default")]
    pub host: String,
    /// 监听端口。
    #[serde(default = "noticer_port_default")]
    pub port: u16,
    /// `/send` 与 `/v1/send` 的 Bearer 令牌；为空表示关闭鉴权（仅限回环）。
    #[serde(default)]
    pub auth_token: String,
    /// `/v1/send/direct` 的独立 Bearer 令牌；为空表示关闭直发端点。
    #[serde(default)]
    pub direct_token: String,
    /// 直发端点与未指定 bridge 时使用的默认 bridge 标识。
    #[serde(default)]
    pub default_bridge: String,
    /// 待发送队列容量（任务个数）。
    #[serde(default = "noticer_queue_capacity_default")]
    pub queue_capacity: usize,
    /// 单次发送超时（秒）；超时后结果未知，返回 504。
    #[serde(default = "noticer_send_timeout_default")]
    pub send_timeout_seconds: f64,
    /// 发送失败时的最大重试次数。
    #[serde(default = "noticer_retry_attempts_default")]
    pub retry_attempts: usize,
    /// 重试间隔（秒）。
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
    /// 房间名 → 房间定义；名字即 `/v1/send` 的 `room` 字段取值。
    #[serde(default)]
    pub rooms: BTreeMap<String, NoticerRoom>,
}

/// `Default` 实现：默认关闭，监听回环 10020，无令牌，限额取上述默认值。
impl Default for NoticerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: noticer_host_default(),
            port: noticer_port_default(),
            auth_token: String::new(),
            direct_token: String::new(),
            default_bridge: String::new(),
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
            rooms: BTreeMap::new(),
        }
    }
}

impl NoticerConfig {
    /// 校验配置合法性；未启用时直接放行。
    ///
    /// 检查分四组：各项限额落在 `1..=硬上限` 且层层不小于下级上限
    /// （单图 ≤ 多图总量 ≤ 队列总量）、监听非回环地址必须配令牌、
    /// 启用中的 bridge 标识不得重复、房间必须引用已启用 bridge 且 `room_id` 非零、
    /// `default_bridge` 必填且已启用。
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

        // localhost 与环回 IP（127.0.0.1 / ::1）视为本机访问，允许不配令牌。
        let host = self.host.trim();
        let loopback = host.eq_ignore_ascii_case("localhost")
            || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
        anyhow::ensure!(
            loopback || !self.auth_token.trim().is_empty(),
            "noticer 监听非回环地址时必须配置 auth_token"
        );

        let mut bridge_keys = std::collections::HashSet::new();
        for bridge in bridges.iter().filter(|bridge| bridge.enable) {
            anyhow::ensure!(
                bridge_keys.insert(bridge.key().to_string()),
                "启用的 bridge 标识重复: {}",
                bridge.key()
            );
        }
        for (name, room) in &self.rooms {
            anyhow::ensure!(!name.trim().is_empty(), "noticer 房间名不能为空");
            anyhow::ensure!(
                bridge_keys.contains(room.bridge.trim()),
                "noticer 房间 {name} 引用了未启用的 bridge: {}",
                room.bridge
            );
            anyhow::ensure!(room.room_id != 0, "noticer 房间 {name} 的 room_id 不能为 0");
        }
        anyhow::ensure!(
            !self.default_bridge.trim().is_empty(),
            "启用 noticer 时必须配置 default_bridge"
        );
        anyhow::ensure!(
            bridge_keys.contains(self.default_bridge.trim()),
            "noticer default_bridge 未启用: {}",
            self.default_bridge
        );
        Ok(())
    }
}

/// Noticer 中的一个房间：投递到哪个 bridge 的哪个会话。
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct NoticerRoom {
    /// 承担发送的 bridge 标识，必须对应一个启用中的 bridge。
    pub bridge: String,
    /// 房间（群 / 私聊）ID；0 视为未配置。
    pub room_id: i64,
    /// 可选说明，仅用于 `/status` 展示。
    #[serde(default)]
    pub description: String,
}
