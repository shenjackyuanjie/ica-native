//! 只读 Bridge、语言与分组外观，避免引入全局配置存储、写回、Noticer 及其他服务。

use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
pub struct Config {
    pub lang: Option<String>,
    pub bridges: Vec<IcaBridge>,
    #[serde(default)]
    pub custom_chat: GroupOptions,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct GroupOptions {
    pub disable_chat_group: bool,
    pub disable_chat_group_dot: bool,
    pub hide_chat_group_sidebar: bool,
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

#[derive(Deserialize)]
pub struct IcaBridge {
    /// 路由只看内部序号，展示名允许重复。
    #[serde(skip)]
    pub name: String,
    #[serde(default, rename = "name")]
    pub label: String,
    pub url: String,
    pub private_key: String,
    #[serde(default = "enabled")]
    pub enable: bool,
    #[serde(default)]
    pub allow_protocol_mismatch: bool,
}

fn enabled() -> bool {
    true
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

pub fn parse(source: &str) -> Result<Config, &'static str> {
    let config: Config = toml::from_str(source).map_err(|_| "Bridge 配置格式无效")?;
    let mut bridges = Vec::new();
    for mut bridge in config.bridges.into_iter().filter(|b| b.enable) {
        if hex::decode_to_slice(&bridge.private_key, &mut [0u8; 32]).is_err() {
            return Err("Bridge 私钥格式无效");
        }
        // Engine.IO 自行选择 ws/wss，原始基址还要用于 HTTP API，不能改写路径和参数。
        if !valid_endpoint(&bridge.url) {
            return Err("Bridge 地址无效，需要带主机的 http、https、ws 或 wss 地址");
        }
        // 原 run_bridge 会把空名称回退为 URL。改用不泄漏地址且不会重名的内部键。
        bridge.name = (bridges.len() + 1).to_string();
        bridge.label = if bridge.label.contains("://") {
            String::new()
        } else {
            bridge
                .label
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(18)
                .collect()
        };
        bridges.push(bridge);
    }
    if bridges.is_empty() {
        return Err("没有启用的 Bridge");
    }
    Ok(Config { bridges, ..config })
}
