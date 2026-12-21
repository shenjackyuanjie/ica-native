//! 应用配置：持久化到 `ica_native.toml` 的 `IcaCfg` 及各分段设置。
//!
//! 本 crate 只定义「配置长什么样、默认值是什么、怎么校验」；文件的读取、写入与
//! 路径解析由 [`paths`] 统一提供，内部 `store` 模块负责文件读取、写入与原子替换；界面编辑位于宿主。
//! 因为允许同时连接多个 bridge，顶层用 `bridges` 列表，其余按功能分段。

pub mod chat_groups;
pub mod cpui;
pub mod legacy;
pub mod migration;
pub mod noticer;
pub mod paths;
mod store;

pub use chat_groups::ChatGroups;
pub use cpui::CpuiConfig;
pub use noticer::{NoticerBridgeConfig, NoticerConfig, NoticerRoom};
use serde::{Deserialize, Serialize};
use std::fmt::Display;
pub use store::{ConfigPaths, ConfigStore, default_config_path};

/// 配置文件
///
/// 考虑到允许你同时连接多个 bridge, 所以这玩意做的有点复杂
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct IcaCfg {
    /// CPUI 控件语言；原版保存共享配置时保留此项。
    pub lang: Option<String>,
    /// 打开聊天列表搜索结果后保留关键字；连接与演示模式共享。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_chat_list_search_on_open: bool,
    /// bridge 列表
    #[serde(default)]
    pub bridges: Vec<IcaBridge>,
    /// 屏幕相关设置；未配置时保持缺失，避免保存时注入默认段改变 CPUI 窗口几何。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<Screen>,
    /// Noticer 全局配置；令牌与房间按 bridge 配置在 `IcaBridge::noticer`。
    #[serde(default)]
    pub noticer: NoticerConfig,
    /// CPUI 专属偏好；两段都未保存时序列化省略整个 `[cpui]` 段。
    #[serde(default, skip_serializing_if = "CpuiConfig::is_empty")]
    pub cpui: CpuiConfig,
}

/// `Display` 实现：把配置序列化为 TOML 文本，供日志与调试输出复用。
impl Display for IcaCfg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = toml::to_string_pretty(self).expect("配置序列化为 TOML 失败");
        f.write_str(&text)
    }
}

/// `Default` 实现：无 Bridge、无窗口段，Noticer 与 CPUI 偏好取默认值。
impl Default for IcaCfg {
    fn default() -> Self {
        Self {
            lang: None,
            keep_chat_list_search_on_open: false,
            bridges: Vec::new(),
            screen: None,
            noticer: NoticerConfig::default(),
            cpui: CpuiConfig::default(),
        }
    }
}

/// 默认你写上去就是启用喽
fn ica_bridge_enable_default() -> bool {
    true
}

impl IcaCfg {
    /// 校验全部启用中 bridge 的私钥；Noticer 配置独立校验，错误不影响主配置。
    pub fn validate_private_keys(&self) -> anyhow::Result<()> {
        for (idx, bridge) in self.bridges.iter().enumerate() {
            if !bridge.enable {
                continue;
            }
            if bridge.private_key.trim().is_empty() {
                anyhow::bail!(
                    "bridge private_key 为空: index={} name={} url={}",
                    idx,
                    bridge.name,
                    bridge.url
                );
            }
            let bytes = match hex::decode(&bridge.private_key) {
                Ok(b) => b,
                Err(e) => {
                    anyhow::bail!(
                        "bridge private_key 解析失败: index={} name={} url={} err={}",
                        idx,
                        bridge.name,
                        bridge.url,
                        e
                    );
                }
            };
            if bytes.len() != 32 {
                anyhow::bail!(
                    "bridge private_key 长度不是32字节: index={} name={} url={} len={}",
                    idx,
                    bridge.name,
                    bridge.url,
                    bytes.len()
                );
            }
        }
        Ok(())
    }
}

/// 具体 bridge 的配置
///
/// ## 登录功能
///
/// 理论上应该可以支持你去使用 ica native 让 bridge 登录
///
/// 但是考虑到会需要解析一些网页之类的, 还是请使用 icalingua 本体进行登录
///
/// 因此其实这玩意挺简洁的就是了
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct IcaBridge {
    /// bridge 名称（用于区分多 bridge）
    pub name: String,
    /// Socket.IO 服务器 URL
    pub url: String,
    /// Socket.IO 的 Ed25519 私钥
    pub private_key: String,
    /// 是否启用该 bridge
    #[serde(default = "ica_bridge_enable_default")]
    pub enable: bool,
    /// 允许连接协议版本与客户端预期不一致的 Bridge。
    #[serde(default)]
    pub allow_protocol_mismatch: bool,
    /// 该账号在 Noticer 中的独立令牌与房间配置；缺省不参与 Noticer。
    #[serde(default)]
    pub noticer: NoticerBridgeConfig,
}

impl IcaBridge {
    /// bridge 标识：优先取名称，名称为空时回退为 URL（保证非空且稳定）。
    ///
    /// Noticer 房间、Bridge 注册表等都以该标识为键。
    pub fn key(&self) -> &str {
        if self.name.is_empty() {
            &self.url
        } else {
            &self.name
        }
    }
}

/// CPUI 主窗初始几何设置。
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Screen {
    /// 窗口初始宽度（逻辑像素）。
    #[serde(default = "screen_width_default")]
    pub width: f32,
    /// 窗口初始高度（逻辑像素）。
    #[serde(default = "screen_height_default")]
    pub height: f32,
    /// 初始化时是否窗口居中。
    #[serde(default = "screen_centered_default")]
    pub centered: bool,
}

/// 窗口初始宽度默认值（与 CPUI 主窗默认一致）。
fn screen_width_default() -> f32 {
    1180.0
}
/// 窗口初始高度默认值（与 CPUI 主窗默认一致）。
fn screen_height_default() -> f32 {
    780.0
}
/// 默认居中。
fn screen_centered_default() -> bool {
    true
}

/// `Default` 实现：1180×780、居中，与 CPUI 主窗初始几何一致。
impl Default for Screen {
    fn default() -> Self {
        Self {
            width: screen_width_default(),
            height: screen_height_default(),
            centered: screen_centered_default(),
        }
    }
}

/// 普通视图最多参与渲染的节点数；超出部分在布局阶段被裁掉，保证帧率。
fn relation_network_max_visible_nodes_default() -> usize {
    2_500
}

/// 聚焦节点后一跳视图的节点上限（比普通视图宽，用于围绕焦点展开）。
fn relation_network_max_visible_nodes_focused_default() -> usize {
    6_000
}

/// 普通视图最多绘制的连线数。
fn relation_network_max_drawn_links_default() -> usize {
    2_500
}

/// 聚焦视图最多绘制的连线数。
fn relation_network_max_drawn_links_focused_default() -> usize {
    6_000
}

/// 最多绘制标签的节点数，防止密集图里文字互相重叠。
fn relation_network_max_labels_default() -> usize {
    350
}

/// 节点数超过该值时自动关闭标签（先于 max_labels 生效的整体开关）。
fn relation_network_auto_hide_labels_node_threshold_default() -> usize {
    2_000
}

/// 节点数超过该值时自动隐藏「共同群好友」这类中间关系，突出核心结构。
fn relation_network_auto_hide_acquaintance_node_threshold_default() -> usize {
    10_000
}

/// 节点数超过该值时自动隐藏「仅同群」的弱关系节点。
fn relation_network_auto_hide_stranger_node_threshold_default() -> usize {
    50_000
}

/// 力导向布局的近距离斥力强度；越大密集节点越容易被推开。
fn relation_network_force_repulsion_strength_default() -> f32 {
    0.32
}

/// “自己”到好友节点的基础弹簧长度。
fn relation_network_force_friend_link_length_default() -> f32 {
    1.05
}

/// “自己”到群节点的基础弹簧长度（比好友更长，形成外圈）。
fn relation_network_force_group_link_length_default() -> f32 {
    2.40
}

/// 群节点到普通成员节点的弹簧目标长度（较短，使成员聚在群周围）。
fn relation_network_force_group_member_link_length_default() -> f32 {
    0.28
}

/// QQ 关系网的渲染与布局设置；数值同时影响帧率与可读性，按机器性能调节。
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct RelationNetworkSetting {
    /// 普通视图最多参与渲染的节点数
    #[serde(default = "relation_network_max_visible_nodes_default")]
    pub max_visible_nodes: usize,
    /// 聚焦节点后一跳视图最多参与渲染的节点数
    #[serde(default = "relation_network_max_visible_nodes_focused_default")]
    pub max_visible_nodes_focused: usize,
    /// 普通视图最多绘制的连线数
    #[serde(default = "relation_network_max_drawn_links_default")]
    pub max_drawn_links: usize,
    /// 聚焦节点后一跳视图最多绘制的连线数
    #[serde(default = "relation_network_max_drawn_links_focused_default")]
    pub max_drawn_links_focused: usize,
    /// 节点数超过该值时不绘制标签
    #[serde(default = "relation_network_max_labels_default")]
    pub max_labels: usize,
    /// 图节点数超过该值时自动关闭标签
    #[serde(default = "relation_network_auto_hide_labels_node_threshold_default")]
    pub auto_hide_labels_node_threshold: usize,
    /// 图节点数超过该值时自动隐藏共同群好友
    #[serde(default = "relation_network_auto_hide_acquaintance_node_threshold_default")]
    pub auto_hide_acquaintance_node_threshold: usize,
    /// 图节点数超过该值时自动隐藏仅同群节点
    #[serde(default = "relation_network_auto_hide_stranger_node_threshold_default")]
    pub auto_hide_stranger_node_threshold: usize,
    /// 力导向近距离斥力强度；数值越大，密集节点之间的间距越明显
    #[serde(default = "relation_network_force_repulsion_strength_default")]
    pub force_repulsion_strength: f32,
    /// “自己”到好友节点的基础弹簧长度；实际长度会按节点稳定散开，默认形成外圈宽带
    #[serde(default = "relation_network_force_friend_link_length_default")]
    pub force_friend_link_length: f32,
    /// “自己”到群节点的基础弹簧长度；实际长度会按节点稳定散开，密集群默认使用更宽范围
    #[serde(default = "relation_network_force_group_link_length_default")]
    pub force_group_link_length: f32,
    /// 群节点到普通成员节点的弹簧目标长度
    #[serde(default = "relation_network_force_group_member_link_length_default")]
    pub force_group_member_link_length: f32,
}

/// `Default` 实现：全部取上述默认值函数。
impl Default for RelationNetworkSetting {
    fn default() -> Self {
        Self {
            max_visible_nodes: relation_network_max_visible_nodes_default(),
            max_visible_nodes_focused: relation_network_max_visible_nodes_focused_default(),
            max_drawn_links: relation_network_max_drawn_links_default(),
            max_drawn_links_focused: relation_network_max_drawn_links_focused_default(),
            max_labels: relation_network_max_labels_default(),
            auto_hide_labels_node_threshold:
                relation_network_auto_hide_labels_node_threshold_default(),
            auto_hide_acquaintance_node_threshold:
                relation_network_auto_hide_acquaintance_node_threshold_default(),
            auto_hide_stranger_node_threshold:
                relation_network_auto_hide_stranger_node_threshold_default(),
            force_repulsion_strength: relation_network_force_repulsion_strength_default(),
            force_friend_link_length: relation_network_force_friend_link_length_default(),
            force_group_link_length: relation_network_force_group_link_length_default(),
            force_group_member_link_length: relation_network_force_group_member_link_length_default(
            ),
        }
    }
}

/// 工作目录和程序目录使用的默认配置文件名。
pub const DEFAULT_CFG_PATH: &str = "ica_native.toml";

/// 指定配置文件路径的环境变量名；优先级低于命令行 `--config`。
pub const CFG_ENV_VAR: &str = "ICA_NATIVE_CONFIG";
