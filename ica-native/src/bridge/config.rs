//! 完整 `ica_native.toml` 的 CPUI 连接视图：校验端点并把启用条目转成内部序号。
//!
//! 配置形状与默认值由 `ica_config::IcaCfg` 统一解析；这里不再复制字段定义，
//! 只保留 CPUI 对地址/私钥/展示名的安全处理、稳定分组键与窗口初始尺寸。

use ica_config::{ConfigStore, IcaCfg};
use sha2::{Digest, Sha256};
use std::path::Path;

/// CPUI 内部连接配置：`name` 是按启用顺序生成的数字序号，只用于协议路由。
#[derive(Debug, Clone)]
pub struct Connection {
    /// 路由只看内部序号，展示名允许重复。
    pub name: String,
    /// 配置文件中稳定标识（IcaBridge::key），Noticer 按它把令牌绑定到启用条目。
    pub key: String,
    /// 清洗后的展示名，不含地址；空名称不泄漏 URL。
    pub label: String,
    pub url: String,
    pub private_key: String,
    pub enable: bool,
    pub allow_protocol_mismatch: bool,
}

/// 解析完整配置后的 CPUI 视图。
pub struct Parsed {
    pub cfg: IcaCfg,
    pub bridges: Vec<Connection>,
}

/// 从磁盘一次读取得到的配置、共享存储与源文本。
pub struct Loaded {
    /// 与配置快照同源的原始文本，供账号注销指纹绑定。
    pub source: String,
    pub cfg: IcaCfg,
    pub store: ConfigStore,
    pub bridges: Vec<Connection>,
}

/// 文件名不暴露地址或账号，配置重排不影响同一服务与登录身份的本地覆盖。
pub fn group_key(endpoint: &[u8; 32], identity: i64) -> String {
    hex::encode(
        Sha256::new()
            .chain_update(endpoint)
            .chain_update(identity.to_be_bytes())
            .finalize(),
    )
}

fn valid_endpoint(raw: &str) -> bool {
    // URL 解析器会把 http:///path 或 http:path 自动修补成带主机的地址。
    // 这里要求配置显式给出主机，不能在登录时把路径当成另一个目标。
    let Some((_, rest)) = raw.split_once("://") else {
        return false;
    };
    if rest.starts_with(['/', '\\']) || raw.chars().any(char::is_control) {
        return false;
    }
    matches!(reqwest::Url::parse(raw), Ok(url)
        if matches!(url.scheme(), "http" | "https" | "ws" | "wss") && url.has_host())
}

fn sanitize_label(name: &str) -> String {
    if name.contains("://") {
        return String::new();
    }
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(18)
        .collect()
}

/// 校验完整配置：只校验启用 Bridge 的私钥与端点；Noticer 配置由独立入口校验。
///
/// 返回的文案不含地址、名称或私钥片段，可直接展示在启动页与配置编辑器。
pub fn validate_cfg(cfg: &IcaCfg) -> Result<(), &'static str> {
    for bridge in cfg.bridges.iter().filter(|bridge| bridge.enable) {
        if hex::decode_to_slice(&bridge.private_key, &mut [0u8; 32]).is_err() {
            return Err("Bridge 私钥格式无效");
        }
        if !valid_endpoint(&bridge.url) {
            return Err("Bridge 地址无效，需要带主机的 http、https、ws 或 wss 地址");
        }
    }
    cfg.validate_private_keys()
        .map_err(|_| "配置校验失败，请检查 Bridge 私钥")?;
    Ok(())
}

/// 把完整配置的启用 Bridge 转成内部序号连接配置；至少需要一个启用条目。
fn connections(cfg: &IcaCfg) -> Result<Vec<Connection>, &'static str> {
    let mut bridges = Vec::new();
    for bridge in cfg.bridges.iter().filter(|bridge| bridge.enable) {
        bridges.push(Connection {
            name: (bridges.len() + 1).to_string(),
            key: bridge.key().to_string(),
            label: sanitize_label(&bridge.name),
            url: bridge.url.clone(),
            private_key: bridge.private_key.clone(),
            enable: true,
            allow_protocol_mismatch: bridge.allow_protocol_mismatch,
        });
    }
    if bridges.is_empty() {
        return Err("没有启用的 Bridge");
    }
    Ok(bridges)
}

/// 解析一份完整 TOML 配置（测试与内存场景不接触磁盘）。
pub fn parse(source: &str) -> Result<Parsed, &'static str> {
    let (source, _) =
        ica_config::cpui::migrate_theme_source(source).map_err(|_| "Bridge 配置格式无效")?;
    let cfg: IcaCfg = toml::from_str(&source).map_err(|_| "Bridge 配置格式无效")?;
    validate_cfg(&cfg)?;
    let bridges = connections(&cfg)?;
    Ok(Parsed { cfg, bridges })
}

/// 以已读取的同一份源文本生成校验后的配置、共享存储与连接列表。
pub fn from_source(path: &Path, source: String) -> Result<Loaded, &'static str> {
    let (source, changed) =
        ica_config::cpui::migrate_theme_source(&source).map_err(|_| "Bridge 配置格式无效")?;
    if changed {
        std::fs::write(path, &source).map_err(|_| "配置迁移后无法写回")?;
    }
    let parsed = parse(&source)?;
    let store = ConfigStore::from_config(parsed.cfg.clone(), path);
    Ok(Loaded {
        source,
        cfg: parsed.cfg,
        store,
        bridges: parsed.bridges,
    })
}

/// CPUI 主窗初始尺寸；缺失 `[screen]` 时保持原有 1180×780 居中行为。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowGeometry {
    pub width: f32,
    pub height: f32,
    pub centered: bool,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            width: 1180.0,
            height: 780.0,
            centered: true,
        }
    }
}

fn positive(value: Option<&toml::Value>) -> Option<f32> {
    let number = match value? {
        toml::Value::Float(value) => *value,
        toml::Value::Integer(value) => *value as f64,
        _ => return None,
    };
    (number.is_finite() && number > 0.0).then_some(number as f32)
}

/// 从原始 TOML 读取显式 `[screen]` 字段；缺失字段沿用 CPUI 原有默认值。
pub fn window_geometry(source: &str) -> WindowGeometry {
    let Ok(table) = toml::from_str::<toml::Table>(source) else {
        return WindowGeometry::default();
    };
    let Some(screen) = table.get("screen").and_then(toml::Value::as_table) else {
        return WindowGeometry::default();
    };
    let mut geometry = WindowGeometry::default();
    if let Some(width) = positive(screen.get("width")) {
        geometry.width = width;
    }
    if let Some(height) = positive(screen.get("height")) {
        geometry.height = height;
    }
    if let Some(centered) = screen.get("centered").and_then(toml::Value::as_bool) {
        geometry.centered = centered;
    }
    geometry
}

/// 启动首帧探测配置中的窗口尺寸；读取或解析失败时退回 CPUI 默认尺寸。
pub fn peek_window(path: &Path) -> WindowGeometry {
    let Ok(source) = std::fs::read_to_string(path) else {
        return WindowGeometry::default();
    };
    window_geometry(&source)
}
