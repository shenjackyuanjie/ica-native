//! 关系网节点的点击、聚焦、多选与视图模式状态转换；不依赖具体 UI 绘制。

use super::layout::RelationViewMode;
use super::state::RelationNetworkState;

/// 处理画布或群列表上的节点点击。
pub fn handle_relation_node_click(relation_network: &mut RelationNetworkState, node_id: String) {
    relation_network.selected_node_id = Some(node_id.clone());
    match relation_network.view_mode {
        RelationViewMode::MultiSelect | RelationViewMode::MultiSelectRelationship => {
            if relation_network.selected_node_ids.contains(&node_id) {
                relation_network.selected_node_ids.remove(&node_id);
            } else {
                relation_network.selected_node_ids.insert(node_id);
            }
            relation_network.view_mode = RelationViewMode::MultiSelect;
        }
        RelationViewMode::Default | RelationViewMode::Focused(_) => {
            relation_network.focused_node_id = Some(node_id.clone());
            relation_network.view_mode = RelationViewMode::Focused(node_id);
            relation_network.reset_view();
        }
    }
}

/// 点击画布空白处退出聚焦/多选关系视图。
pub fn exit_relation_focus_or_multiselect(relation_network: &mut RelationNetworkState) {
    match relation_network.view_mode {
        RelationViewMode::MultiSelectRelationship => {
            relation_network.view_mode = RelationViewMode::MultiSelect;
            relation_network.reset_view();
        }
        RelationViewMode::MultiSelect => {}
        RelationViewMode::Focused(_) => {
            relation_network.focused_node_id = None;
            relation_network.selected_node_id = None;
            relation_network.view_mode = RelationViewMode::Default;
            relation_network.reset_view();
        }
        RelationViewMode::Default => {
            relation_network.focused_node_id = None;
            relation_network.selected_node_id = None;
        }
    }
}

/// 切换多选模式；已勾选至少两个节点时再切一次进入多选关系视图。
pub fn toggle_relation_multi_select(relation_network: &mut RelationNetworkState) {
    match relation_network.view_mode {
        RelationViewMode::MultiSelectRelationship => {
            relation_network.view_mode = RelationViewMode::Default;
            relation_network.selected_node_ids.clear();
            relation_network.reset_view();
        }
        RelationViewMode::MultiSelect => {
            if relation_network.selected_node_ids.len() >= 2 {
                relation_network.view_mode = RelationViewMode::MultiSelectRelationship;
                relation_network.reset_view();
            }
        }
        RelationViewMode::Default | RelationViewMode::Focused(_) => {
            relation_network.focused_node_id = None;
            relation_network.selected_node_id = None;
            relation_network.selected_node_ids.clear();
            relation_network.view_mode = RelationViewMode::MultiSelect;
            relation_network.reset_view();
        }
    }
}

/// 清空全部选中与视图状态，返回总览。
pub fn clear_relation_selection(relation_network: &mut RelationNetworkState) {
    relation_network.focused_node_id = None;
    relation_network.selected_node_id = None;
    relation_network.hovered_node_id = None;
    relation_network.selected_node_ids.clear();
    relation_network.view_mode = RelationViewMode::Default;
    relation_network.reset_view();
}
