//! 应用配置：持久化到 `ica_native.toml` 的 `IcaCfg` 及各分段设置。
//!
//! 本 crate 只定义「配置长什么样、默认值是什么、怎么校验」；文件的读取、写入与
//! 路径解析由 [`paths`] 统一提供，[`store`] 负责文件读取、写入与原子替换；界面编辑位于宿主。
//! 因为允许同时连接多个 bridge，顶层用 `bridges` 列表，其余按功能分段。

pub mod appearance;
pub mod chat_groups;
pub mod cpui;
pub mod migration;
pub mod noticer;
pub mod paths;
mod store;

pub use appearance::ChatAppearanceSettings;
pub use chat_groups::ChatGroups;
pub use cpui::CpuiConfig;
pub use noticer::{NoticerBridgeConfig, NoticerConfig, NoticerRoom};
use serde::{Deserialize, Serialize};
use std::fmt::Display;
pub use store::{ConfigPaths, ConfigStore};
/// tokio 运行时工作线程数默认值。
fn tokio_rt_work_thread_default() -> u32 {
    4
}

/// 图片内存缓存默认上限（128MB）。
fn image_cache_max_bytes_default() -> u64 {
    128 * 1024 * 1024
}

/// 图片磁盘缓存默认上限（1GB）。
fn disk_image_cache_max_bytes_default() -> u64 {
    1024 * 1024 * 1024
}

/// 配置文件
///
/// 考虑到允许你同时连接多个 bridge, 所以这玩意做的有点复杂
///
/// `chat_groups` 是唯一不落盘的字段：分组由 bridge 下发并同步回 bridge，
/// 仅作为运行时状态存在，因此标了 `#[serde(skip)]`。
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct IcaCfg {
    /// CPUI 控件语言；原版保存共享配置时保留此项。
    pub lang: Option<String>,
    /// bridge 列表
    #[serde(default)]
    pub bridges: Vec<IcaBridge>,
    /// 屏幕相关设置；未配置时保持缺失，避免保存时注入默认段改变 CPUI 窗口几何。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<Screen>,
    /// 界面设置相关
    #[serde(default)]
    pub ui_setting: UiSetting,
    /// 聊天分组
    ///
    /// 仅作为运行时状态存在：分组由 bridge 下发并同步回 bridge，不属于本地配置。
    #[serde(skip)]
    pub chat_groups: ChatGroups,
    /// 定制聊天界面选项
    #[serde(default)]
    pub custom_chat: ChatAppearanceSettings,
    /// 旧版客户端的收藏表情目录；仅作贴图一次性迁移候选，保留字段但运行时不再覆盖统一贴图根。
    #[serde(default)]
    pub sticker_path: Option<String>,
    /// 旧版客户端的图片磁盘缓存路径；仅保留配置兼容，CPUI 不应用。
    #[serde(default)]
    pub cache_path: Option<String>,
    /// 旧客户端的图片内存缓存上限（字节）；仅保留配置兼容，CPUI 不应用。
    #[serde(default = "image_cache_max_bytes_default")]
    pub image_cache_max_bytes: u64,
    /// 旧客户端的图片磁盘缓存上限（字节，默认 1GB）；仅保留配置兼容，CPUI 不应用。
    #[serde(default = "disk_image_cache_max_bytes_default")]
    pub disk_image_cache_max_bytes: u64,
    /// 旧客户端的 Tokio 工作线程数；仅保留配置兼容，CPUI 使用固定 runtime 配置。
    #[serde(default = "tokio_rt_work_thread_default")]
    pub tokio_rt_work_thread: u32,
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

/// `Default` 实现：全部字段取各自的 `*_default` 函数，bridge 列表为空。
impl Default for IcaCfg {
    fn default() -> Self {
        Self {
            lang: None,
            bridges: Vec::new(),
            screen: None,
            ui_setting: UiSetting::default(),
            chat_groups: ChatGroups::default(),
            custom_chat: ChatAppearanceSettings::default(),
            sticker_path: None,
            cache_path: None,
            image_cache_max_bytes: image_cache_max_bytes_default(),
            disk_image_cache_max_bytes: disk_image_cache_max_bytes_default(),
            tokio_rt_work_thread: tokio_rt_work_thread_default(),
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

/// 窗口与渲染相关的屏幕设置。
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Screen {
    /// 窗口初始宽度（逻辑像素）。
    #[serde(default = "screen_width_default")]
    pub width: f32,
    /// 窗口初始高度（逻辑像素）。
    #[serde(default = "screen_height_default")]
    pub height: f32,
    /// 旧客户端的垂直同步设置；仅保留配置兼容，CPUI 不应用。
    #[serde(default = "screen_vsync_default")]
    pub vsync: bool,
    /// 旧客户端的渲染后端；仅保留配置兼容，CPUI 不应用。
    #[serde(default)]
    pub renderer: RendererBackend,
    /// 旧客户端的 WGPU 图形 API；仅保留配置兼容，CPUI 不应用。
    #[serde(default)]
    pub wgpu_backend: WgpuBackend,
    /// 初始化时是否窗口居中。
    #[serde(default = "screen_centered_default")]
    pub centered: bool,
}

/// 旧客户端的渲染后端选择；仅保留解析与回写兼容，CPUI 不应用。
#[derive(Debug, Default, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RendererBackend {
    /// 旧客户端低内存的 OpenGL 后端；保留为缺省值，保证缺失字段的旧配置解析结果不变。
    #[default]
    Glow,
    /// 旧客户端的 WGPU 后端。
    Wgpu,
}

/// 旧客户端的 WGPU 图形 API 选择；保留平台默认值，保证缺失字段的旧配置解析结果不变。
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WgpuBackend {
    /// Direct3D 12（Windows 默认）。
    Dx12,
    /// Vulkan（Linux 默认）。
    Vulkan,
    /// Metal（macOS 默认）。
    Metal,
}

/// `Default` 实现：按编译目标平台选择，未覆盖的平台回退 Vulkan。
impl Default for WgpuBackend {
    fn default() -> Self {
        #[cfg(target_os = "windows")]
        return Self::Dx12;
        #[cfg(target_os = "linux")]
        return Self::Vulkan;
        #[cfg(target_os = "macos")]
        return Self::Metal;
        // 三个平台 cfg 必命中其一，此行仅为满足编译器的返回值检查。
        #[allow(unreachable_code)]
        Self::Vulkan
    }
}

/// 窗口初始宽度默认值。
fn screen_width_default() -> f32 {
    1024.0
}
/// 窗口初始高度默认值。
fn screen_height_default() -> f32 {
    768.0
}
/// 默认开启垂直同步。
fn screen_vsync_default() -> bool {
    true
}
/// 默认不居中（沿用平台行为）。
fn screen_centered_default() -> bool {
    false
}

/// `Default` 实现：1024×768、开 VSync、不居中，后端取各自默认值。
impl Default for Screen {
    fn default() -> Self {
        Self {
            width: screen_width_default(),
            height: screen_height_default(),
            vsync: screen_vsync_default(),
            renderer: RendererBackend::default(),
            wgpu_backend: WgpuBackend::default(),
            centered: screen_centered_default(),
        }
    }
}

/// 已撤回消息重新编辑时，遇到输入框已有草稿的处理策略。
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReEditDraftConflictMode {
    /// 直接用撤回内容覆盖现有草稿（默认）。
    Overwrite,
    /// 把撤回内容追加到现有草稿之后。
    Append,
    /// 已有草稿时跳过恢复，保留用户正在写的内容。
    SkipIfNonEmpty,
}

/// 默认策略：覆盖。
fn reedit_draft_conflict_mode_default() -> ReEditDraftConflictMode {
    ReEditDraftConflictMode::Overwrite
}

/// 界面交互设置：会话切换、发送行为与关系网渲染。
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct UiSetting {
    /// 选择会话后是否自动清空聊天列表搜索框
    #[serde(default = "clear_search_on_room_select_default")]
    pub clear_search_on_room_select: bool,
    /// 切换到已经加载过的会话时，是否再次拉取最新的历史消息
    #[serde(default = "auto_fetch_history_on_room_select_default")]
    pub auto_fetch_history_on_room_select: bool,
    /// 发送消息后是否自动滚动到底部
    #[serde(default = "scroll_to_bottom_after_send_default")]
    pub scroll_to_bottom_after_send: bool,
    /// 已撤回消息重新编辑时，遇到已有草稿如何处理
    #[serde(default = "reedit_draft_conflict_mode_default")]
    pub reedit_draft_conflict_mode: ReEditDraftConflictMode,
    /// QQ 关系网渲染设置
    #[serde(default)]
    pub relation_network: RelationNetworkSetting,
}

/// 默认开启：选中会话后清空搜索框，避免下一个会话被旧关键词过滤。
fn clear_search_on_room_select_default() -> bool {
    true
}

/// 默认关闭，理由见函数体内的兼容性说明。
fn auto_fetch_history_on_room_select_default() -> bool {
    // 与 Icalingua++ 的默认行为保持一致：首次打开只读取 bridge 缓存，
    // 只有用户明确开启该选项后，切换会话才会额外请求协议端漫游历史。
    false
}

/// 默认开启：发送后回到底部，符合即时聊天的预期。
fn scroll_to_bottom_after_send_default() -> bool {
    true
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

/// `Default` 实现：清空搜索、发送后滚动、默认覆盖草稿，关系网取其默认值。
impl Default for UiSetting {
    fn default() -> Self {
        Self {
            clear_search_on_room_select: clear_search_on_room_select_default(),
            auto_fetch_history_on_room_select: auto_fetch_history_on_room_select_default(),
            scroll_to_bottom_after_send: scroll_to_bottom_after_send_default(),
            reedit_draft_conflict_mode: reedit_draft_conflict_mode_default(),
            relation_network: RelationNetworkSetting::default(),
        }
    }
}

/// 默认配置文件路径（相对于进程工作目录）。
pub const DEFAULT_CFG_PATH: &str = "ica_native.toml";

/// 指定配置文件路径的环境变量名；优先级低于命令行 `--config`。
pub const CFG_ENV_VAR: &str = "ICA_NATIVE_CONFIG";
