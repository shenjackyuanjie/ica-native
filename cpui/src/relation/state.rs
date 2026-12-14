//! QQ 关系网窗口状态：图数据、布局缓存、筛选、选择、视图变换与加载进度。
//!
//! `RelationNetworkState` 通过 `Deref` 暴露底层 `RelationLayoutModel`；自动降级只写
//! `auto_hidden` 有效开关，不改写用户显式筛选与标签偏好。

use super::RelationAction;
use super::layout::{
    RELATION_LAYOUT_SCALE, RelationLayoutCache, RelationLayoutModel, RelationViewMode, Vec2,
};
use super::model::RelationGraph;
use std::ops::{Deref, DerefMut};
use std::time::Instant;

/// 关系网窗口持有的全部界面状态。
#[derive(Debug, Clone)]
pub struct RelationNetworkState {
    /// 图数据与布局缓存。
    pub layout: RelationLayoutModel,
    /// 是否把未加载群聊的成员并入图中（点“应用范围”后生效）。
    pub include_unloaded_groups: bool,
    /// 用户显式的是否显示节点标签；自动降级另存 effective 标志。
    pub show_labels: bool,
    /// 成员搜索词。
    pub search_query: String,
    /// 群聊搜索词。
    pub group_search_query: String,
    /// 当前选中节点。
    pub selected_node_id: Option<String>,
    /// 当前悬停节点。
    pub hovered_node_id: Option<String>,
    /// 画布缩放；首帧按 `RELATION_LAYOUT_SCALE` 的倒数初始化。
    pub canvas_zoom: f32,
    /// 画布平移偏移。
    pub canvas_pan: Vec2,
    /// 是否正在“加载全部群成员”。
    pub load_all_active: bool,
    /// 全量加载开始时间。
    pub load_started_at: Option<Instant>,
    /// 全量加载开始时的已加载群数。
    pub load_start_loaded_groups: usize,
    /// 上次重建图时的已加载群数。
    pub load_last_rebuild_loaded_groups: usize,
    /// 视图产生的延迟动作，由关系网宿主在绘制后消费。
    pub pending_action: Option<RelationAction>,
}

impl Default for RelationNetworkState {
    fn default() -> Self {
        Self {
            layout: RelationLayoutModel::default(),
            include_unloaded_groups: true,
            show_labels: true,
            search_query: String::new(),
            group_search_query: String::new(),
            selected_node_id: None,
            hovered_node_id: None,
            canvas_zoom: 1.0 / RELATION_LAYOUT_SCALE,
            canvas_pan: Vec2::ZERO,
            load_all_active: false,
            load_started_at: None,
            load_start_loaded_groups: 0,
            load_last_rebuild_loaded_groups: 0,
            pending_action: None,
        }
    }
}

impl Deref for RelationNetworkState {
    type Target = RelationLayoutModel;
    fn deref(&self) -> &Self::Target {
        &self.layout
    }
}

impl DerefMut for RelationNetworkState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.layout
    }
}

impl RelationNetworkState {
    /// 整体替换图数据；首次有数据时复位视图。
    pub fn replace_graph(&mut self, graph: RelationGraph) {
        let should_reset_view = self.graph.nodes.is_empty();
        self.graph = graph;
        self.graph_revision = self.graph_revision.wrapping_add(1);
        self.layout_cache = RelationLayoutCache::default();
        self.apply_auto_degrade();
        if should_reset_view {
            self.reset_view();
        }
    }

    /// 按当前图规模重算自动降级有效开关；图缩小后自动恢复。
    pub fn apply_auto_degrade(&mut self) {
        let node_count = self.graph.nodes.len();
        let setting = self.render_setting.clone();
        self.auto_hidden = super::layout::RelationAutoHidden {
            labels: node_count > setting.auto_hide_labels_node_threshold,
            acquaintances: node_count > setting.auto_hide_acquaintance_node_threshold,
            strangers: node_count > setting.auto_hide_stranger_node_threshold,
        };
    }

    /// 当前是否实际绘制标签：用户显式开关与自动降级共同决定。
    pub fn effective_show_labels(&self) -> bool {
        self.show_labels && !self.auto_hidden.labels
    }

    /// 复位到“适应画布”。
    pub fn reset_view(&mut self) {
        self.canvas_zoom = 1.0 / RELATION_LAYOUT_SCALE;
        self.canvas_pan = Vec2::ZERO;
    }

    /// 清空当前图与选择/模式，保留用户筛选、标签开关与渲染设置。
    pub fn clear_for_account(&mut self) {
        self.replace_graph(RelationGraph::default());
        self.focused_node_id = None;
        self.selected_node_ids.clear();
        self.view_mode = RelationViewMode::Default;
        self.selected_node_id = None;
        self.hovered_node_id = None;
        self.layout_cache = RelationLayoutCache::default();
        self.reset_view();
    }
}
