use super::super::interaction::*;
use super::super::layout::*;
use super::super::model::*;
use super::super::state::RelationNetworkState;
use super::super::view::canvas::set_relation_canvas_zoom;
use cpui::Rect;
use std::collections::HashMap;

fn node(id: &str, kind: RelationNodeKind, radius: f32) -> RelationNode {
    RelationNode {
        id: id.into(),
        name: id.into(),
        kind,
        value: 1,
        radius,
        size_level: 0,
        qq: None,
        group_id: None,
        member_count: None,
        common_group_count: 0,
        role: String::new(),
    }
}

fn sample_state() -> RelationNetworkState {
    let nodes = vec![
        node("u:1", RelationNodeKind::Friend, 8.0),
        node("g:1", RelationNodeKind::Group, 20.0),
    ];
    let index = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.clone(), i))
        .collect::<HashMap<_, _>>();
    let graph = RelationGraph {
        nodes,
        links: vec![RelationLink {
            source: "g:1".into(),
            target: "u:1".into(),
        }],
        node_index: index,
        group_node_indices: vec![1],
        node_counts: RelationNodeCounts::default(),
        loaded_group_count: 0,
        total_group_count: 1,
    };
    let mut state = RelationNetworkState::default();
    state.replace_graph(graph);
    let visible = visible_relation_node_ids(&state, "");
    state.layout_cache = build_relation_layout_cache(&state, 1, visible);
    state
}

#[test]
fn zoom_keeps_anchor_world_point_fixed_and_clamps_range() {
    let mut state = sample_state();
    let canvas = Rect::new(0.0, 0.0, 800.0, 600.0);
    let anchor = Vec2::new(300.0, 220.0);
    let before = RelationCanvasTransform::new(
        canvas,
        state.canvas_zoom,
        state.canvas_pan,
        relation_force_canvas_max_radius(&state),
    );
    let center = before.position(Vec2::ZERO);
    let unit = before.position(Vec2::new(1.0, 0.0)) - center;
    let world = Vec2::new(
        (anchor.x - center.x) / unit.x,
        (anchor.y - center.y) / unit.x,
    );
    assert!((before.position(world) - anchor).length() < 0.01);

    let zoom = state.canvas_zoom * 2.0;
    set_relation_canvas_zoom(&mut state, zoom, anchor, canvas);
    let after = RelationCanvasTransform::new(
        canvas,
        state.canvas_zoom,
        state.canvas_pan,
        relation_force_canvas_max_radius(&state),
    );
    assert!(
        (after.position(world) - anchor).length() < 0.01,
        "缩放锚点下的世界坐标保持不动"
    );
    assert!((state.canvas_zoom - zoom).abs() < 0.0001);

    set_relation_canvas_zoom(&mut state, 100.0, anchor, canvas);
    assert!((state.canvas_zoom - 4.0).abs() < 0.0001);
    set_relation_canvas_zoom(&mut state, 0.00001, anchor, canvas);
    assert!((state.canvas_zoom - 0.05).abs() < 0.0001);
}

#[test]
fn node_clicks_focus_or_toggle_multi_selection_and_blank_click_exits_modes() {
    let mut state = sample_state();
    state.canvas_pan = Vec2::new(40.0, -20.0);
    handle_relation_node_click(&mut state, "g:1".into());
    assert_eq!(state.view_mode, RelationViewMode::Focused("g:1".into()));
    assert_eq!(state.selected_node_id.as_deref(), Some("g:1"));
    assert_eq!(state.canvas_pan, Vec2::ZERO, "进入聚焦复位画布");

    // 聚焦态切多选：清空焦点与选择，点击在勾选/取消间切换。
    toggle_relation_multi_select(&mut state);
    assert_eq!(state.view_mode, RelationViewMode::MultiSelect);
    assert!(state.selected_node_id.is_none() && state.focused_node_id.is_none());
    handle_relation_node_click(&mut state, "u:1".into());
    handle_relation_node_click(&mut state, "g:1".into());
    assert_eq!(state.selected_node_ids.len(), 2);
    toggle_relation_multi_select(&mut state);
    assert_eq!(state.view_mode, RelationViewMode::MultiSelectRelationship);
    // 空白点击从关系视图退回多选，保留勾选；再次空白点击（多选）不变。
    exit_relation_focus_or_multiselect(&mut state);
    assert_eq!(state.view_mode, RelationViewMode::MultiSelect);
    assert_eq!(state.selected_node_ids.len(), 2);
    exit_relation_focus_or_multiselect(&mut state);
    assert_eq!(state.selected_node_ids.len(), 2);

    // 多选不足两个节点时不能进入关系视图；退出关系视图清空勾选。
    toggle_relation_multi_select(&mut state);
    assert_eq!(state.view_mode, RelationViewMode::MultiSelectRelationship);
    toggle_relation_multi_select(&mut state);
    assert_eq!(state.view_mode, RelationViewMode::Default);
    assert!(state.selected_node_ids.is_empty());

    handle_relation_node_click(&mut state, "u:1".into());
    exit_relation_focus_or_multiselect(&mut state);
    assert_eq!(state.view_mode, RelationViewMode::Default);
    assert!(state.selected_node_id.is_none() && state.focused_node_id.is_none());
    toggle_relation_multi_select(&mut state);
    handle_relation_node_click(&mut state, "u:1".into());
    toggle_relation_multi_select(&mut state);
    assert_eq!(state.view_mode, RelationViewMode::MultiSelect);
}
