//! 关系网中央画布：CPUI Canvas/Painter 绘制、手动命中、平移缩放与悬停详情卡。

use super::super::interaction::{exit_relation_focus_or_multiselect, handle_relation_node_click};
use super::super::layout::{
    RELATION_LAYOUT_SCALE, RelationCanvasTransform, RelationViewMode, Vec2,
    advance_relation_force_layout, build_relation_layout_cache, pause_relation_force_layout,
    relation_force_canvas_max_radius, relation_node_by_id, relation_view_cache_key,
    visible_relation_node_ids,
};
use super::super::model::{RelationNode, RelationNodeKind};
use super::super::theme::{
    RelationPerformanceLevel, RelationTheme, relation_performance_level, rgb_color,
};
use super::super::{DragButton, DragState, Relation};
use cpui::{CursorIcon, Font, Painter, Path, Pinch, Rect, Sizing, StrokeStyle, Ui};
use std::time::Instant;

#[derive(Clone, Copy)]
struct FrameInput {
    pointer: Option<(f32, f32)>,
    pressed: bool,
    down: bool,
    middle_pressed: bool,
    middle_down: bool,
    cancel: bool,
    scroll: f32,
}

fn frame_input(ui: &Ui<'_>) -> FrameInput {
    let input = ui.input();
    FrameInput {
        pointer: input.pointer,
        pressed: input.pressed,
        down: input.down,
        middle_pressed: input.middle_pressed,
        middle_down: input.middle_down,
        cancel: input.cancel,
        scroll: input.scroll,
    }
}

/// 画布右下角缩放/适应按钮的局部命中矩形。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasControls {
    pub zoom_out: Rect,
    pub zoom_in: Rect,
    pub fit: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasControl {
    ZoomOut,
    ZoomIn,
    Fit,
}

impl CanvasControls {
    pub fn new(width: f32, height: f32) -> Self {
        let button_w = 34.0;
        let button_h = 30.0;
        let right = width - 12.0;
        let bottom = height - 12.0;
        Self {
            zoom_out: Rect::new(
                right - 82.0,
                bottom - button_h * 2.0 - 6.0,
                button_w,
                button_h,
            ),
            zoom_in: Rect::new(
                right - 34.0,
                bottom - button_h * 2.0 - 6.0,
                button_w,
                button_h,
            ),
            fit: Rect::new(right - 82.0, bottom - button_h, 82.0, button_h),
        }
    }

    pub fn hit(&self, point: (f32, f32)) -> Option<CanvasControl> {
        let (x, y) = point;
        let inside =
            |rect: Rect| x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h;
        if inside(self.zoom_out) {
            Some(CanvasControl::ZoomOut)
        } else if inside(self.zoom_in) {
            Some(CanvasControl::ZoomIn)
        } else if inside(self.fit) {
            Some(CanvasControl::Fit)
        } else {
            None
        }
    }
}

/// 以画布局部坐标设置缩放，锚点在世界中的位置保持不变，缩放钳制 0.05–4。
pub fn set_relation_canvas_zoom(
    state: &mut super::super::state::RelationNetworkState,
    zoom: f32,
    anchor: Vec2,
    rect: Rect,
) {
    let previous = state.canvas_zoom.max(0.01);
    let zoom = zoom.clamp(0.05, 4.0);
    let scale = zoom / previous;
    let center = Vec2::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    let anchor_from_center = anchor - center;
    state.canvas_pan = anchor_from_center - (anchor_from_center - state.canvas_pan) * scale;
    state.canvas_zoom = zoom;
}

/// 计算节点的屏幕绘制半径：模型半径归一化后按性能档位映射，再按缩放开方根微调。
pub fn relation_node_draw_radius(
    node: &RelationNode,
    performance: RelationPerformanceLevel,
    zoom: f32,
) -> f32 {
    let normalized = ((node.radius - 8.0) / 36.0).clamp(0.0, 1.0);
    let (min_radius, max_radius) = match performance.index {
        0 => (6.0, 28.0),
        1 => (5.0, 20.0),
        2 => (3.8, 13.0),
        3 => (3.0, 8.0),
        _ => (2.4, 5.5),
    };
    let kind_boost = if node.kind == RelationNodeKind::SelfUser {
        2.5
    } else {
        0.0
    };
    ((min_radius + (max_radius - min_radius) * normalized + kind_boost)
        * zoom.sqrt().clamp(0.75, 1.8))
    .max(2.0)
}

fn node_screen_radius(
    state: &super::super::state::RelationNetworkState,
    node: &RelationNode,
    performance: RelationPerformanceLevel,
) -> f32 {
    let base = relation_node_draw_radius(node, performance, state.canvas_zoom);
    if state.view_mode == RelationViewMode::MultiSelect
        && state.selected_node_ids.contains(&node.id)
    {
        base * 1.18
    } else {
        base
    }
}

/// 画布局部坐标下的节点命中测试（半径 + 3px，后绘制者优先覆盖）。
pub fn relation_node_at(
    state: &super::super::state::RelationNetworkState,
    canvas: Rect,
    pointer: Vec2,
) -> Option<String> {
    let cache = &state.layout_cache;
    if cache.visible_ids.is_empty() {
        return None;
    }
    let transform = RelationCanvasTransform::new(
        canvas,
        state.canvas_zoom,
        state.canvas_pan,
        relation_force_canvas_max_radius(state),
    );
    let performance = relation_performance_level(cache.visible_ids.len());
    let mut hovered = None;
    for &node_index in &cache.visible_node_indices {
        let Some(node) = state.graph.nodes.get(node_index) else {
            continue;
        };
        let Some(position) = cache.unit_positions.get(&node.id).copied() else {
            continue;
        };
        let pos = transform.position(position);
        let radius = node_screen_radius(state, node, performance);
        if pointer.distance(pos) <= radius + 3.0 {
            hovered = Some(node.id.clone());
        }
    }
    hovered
}

/// 按最大宽度截断画布文字并加省略号；Painter 本身不截断。
fn fit_text(painter: &Painter<'_>, font: Font, text: &str, max_width: f32) -> String {
    if painter.measure(font, text) <= max_width {
        return text.to_string();
    }
    let mut output = String::new();
    for ch in text.chars() {
        let mut candidate = output.clone();
        candidate.push(ch);
        candidate.push('…');
        if painter.measure(font, &candidate) > max_width {
            break;
        }
        output.push(ch);
    }
    output.push('…');
    output
}

/// 绘制关系网画布并处理平移、缩放、点击等输入。
pub fn show(ui: &mut Ui<'_>, relation: &mut Relation, theme: &RelationTheme) {
    let input = frame_input(ui);
    let query = relation.state.search_query.trim().to_lowercase();
    let view_key = relation_view_cache_key(&relation.state, &query);
    if relation.state.layout_cache.view_key != view_key {
        let visible = visible_relation_node_ids(&relation.state, &query);
        relation.state.layout_cache =
            build_relation_layout_cache(&relation.state, view_key, visible);
    }
    let force_animation_enabled =
        !relation.state.load_all_active && relation.progress.loading_groups == 0;
    let repaint_after = if force_animation_enabled {
        advance_relation_force_layout(&mut relation.state, Instant::now())
    } else {
        pause_relation_force_layout(&mut relation.state);
        None
    };
    if let Some(wait) = repaint_after {
        ui.request_repaint_after(wait);
    }

    // 用上一帧画布矩形把窗口指针换算成画布局部坐标；首帧矩形为空时不命中。
    let known_rect = relation
        .canvas_rect
        .filter(|rect| rect.w > 0.0 && rect.h > 0.0);
    let local_pointer_known = known_rect.and_then(|rect| {
        input.pointer.and_then(|(x, y)| {
            let inside = x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h;
            inside.then_some(Vec2::new(x - rect.x, y - rect.y))
        })
    });
    if let Some(rect) = known_rect {
        let local = Rect::new(0.0, 0.0, rect.w, rect.h);
        relation.state.hovered_node_id = local_pointer_known
            .and_then(|pointer| relation_node_at(&relation.state, local, pointer));
    }
    let paint_pointer = local_pointer_known;
    let state_snapshot = &relation.state;
    let response = ui
        .canvas(Sizing::FILL, Sizing::FILL)
        .aria_label("QQ 关系网画布")
        .paint(|p| paint_canvas(p, state_snapshot, theme, paint_pointer));
    let rect = response.rect();
    let rect_ready = rect.w > 0.0 && rect.h > 0.0;
    if rect_ready {
        relation.canvas_rect = Some(rect);
    }
    let local_rect = if rect_ready {
        Rect::new(0.0, 0.0, rect.w, rect.h)
    } else {
        known_rect.map_or(Rect::new(0.0, 0.0, 0.0, 0.0), |r| {
            Rect::new(0.0, 0.0, r.w, r.h)
        })
    };
    let pointer_local = input.pointer.and_then(|(x, y)| {
        if !rect_ready {
            return None;
        }
        let inside = x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h;
        inside.then_some(Vec2::new(x - rect.x, y - rect.y))
    });
    if rect_ready {
        relation.state.hovered_node_id = pointer_local
            .and_then(|pointer| relation_node_at(&relation.state, local_rect, pointer));
    }
    let controls = CanvasControls::new(local_rect.w, local_rect.h);
    let control_hover = pointer_local.and_then(|pointer| controls.hit((pointer.x, pointer.y)));

    // 滚轮与触摸板/Command+滚轮捏合缩放；CPUI 滚轮正向向下，取负使向上滚放大。
    let pinch: Option<Pinch> = ui.pinch_on(&response);
    if rect_ready {
        let wheel_inside = pointer_local.is_some();
        let wheel_factor = if wheel_inside && input.scroll != 0.0 {
            (-input.scroll * 0.0025).exp()
        } else {
            1.0
        };
        let pinch_factor = pinch.map_or(1.0, |pinch| pinch.factor);
        let factor = wheel_factor * pinch_factor;
        if (factor - 1.0).abs() > f32::EPSILON {
            let anchor = pinch
                .map(|pinch| Vec2::new(pinch.center.0, pinch.center.1))
                .or(pointer_local)
                .unwrap_or(Vec2::new(local_rect.w * 0.5, local_rect.h * 0.5));
            let zoom = relation.state.canvas_zoom * factor;
            set_relation_canvas_zoom(&mut relation.state, zoom, anchor, local_rect);
            ui.request_repaint();
        }
    }

    // 主键/中键拖拽平移：自行跟踪上一帧指针，CPUI Response 没有 drag_delta。
    let hovered_canvas = response.hovered() || pointer_local.is_some();
    if relation.drag.is_none() && hovered_canvas && pointer_local.is_some() {
        if input.pressed {
            relation.drag = input.pointer.map(|last| DragState {
                button: DragButton::Primary,
                last,
                moved: false,
            });
        } else if input.middle_pressed {
            relation.drag = input.pointer.map(|last| DragState {
                button: DragButton::Middle,
                last,
                moved: false,
            });
        }
    }
    let mut drag_moved = false;
    if let Some(mut drag) = relation.drag {
        let held = match drag.button {
            DragButton::Primary => input.down && !input.cancel,
            DragButton::Middle => input.middle_down && !input.cancel,
        };
        if !held {
            drag_moved = drag.moved;
            relation.drag = None;
        } else if let Some(pointer) = input.pointer {
            let (dx, dy) = (pointer.0 - drag.last.0, pointer.1 - drag.last.1);
            if dx != 0.0 || dy != 0.0 {
                relation.state.canvas_pan += Vec2::new(dx, dy);
                drag.last = pointer;
                if dx.abs().max(dy.abs()) > 0.5 {
                    drag.moved = true;
                }
                relation.drag = Some(drag);
                ui.request_repaint();
            }
            drag_moved = drag.moved;
        }
    }

    // 点击：缩放按钮优先，其次节点，再空白退出当前视图。
    if response.clicked()
        && !drag_moved
        && let Some(pointer) = pointer_local
    {
        if let Some(control) = controls.hit((pointer.x, pointer.y)) {
            match control {
                CanvasControl::ZoomOut => {
                    let center = Vec2::new(local_rect.w * 0.5, local_rect.h * 0.5);
                    let zoom = relation.state.canvas_zoom / 1.25;
                    set_relation_canvas_zoom(&mut relation.state, zoom, center, local_rect);
                }
                CanvasControl::ZoomIn => {
                    let center = Vec2::new(local_rect.w * 0.5, local_rect.h * 0.5);
                    let zoom = relation.state.canvas_zoom * 1.25;
                    set_relation_canvas_zoom(&mut relation.state, zoom, center, local_rect);
                }
                CanvasControl::Fit => relation.state.reset_view(),
            }
            ui.request_repaint();
        } else if let Some(node_id) = relation.state.hovered_node_id.clone() {
            handle_relation_node_click(&mut relation.state, node_id);
            ui.request_repaint();
        } else {
            exit_relation_focus_or_multiselect(&mut relation.state);
            ui.request_repaint();
        }
    }

    if response.hovered() || pointer_local.is_some() {
        if control_hover.is_some() {
            ui.set_cursor(CursorIcon::Pointer);
        } else if relation.drag.is_some() {
            ui.set_cursor(CursorIcon::Grabbing);
        } else {
            ui.set_cursor(CursorIcon::Grab);
        }
    }
}

fn paint_button(p: &mut Painter<'_>, rect: Rect, label: &str, theme: &RelationTheme) {
    p.rounded(rect, 6.0, theme.button_fill);
    let mut path = Path::new();
    path.rounded_rect(rect, 6.0);
    p.stroke_path(&path, StrokeStyle::new(1.0), theme.button_border);
    let font = Font::ui(13.0);
    let width = p.measure(font, label);
    p.text(
        font,
        (rect.x + (rect.w - width) * 0.5, rect.y + 7.0),
        label,
        theme.control_text,
    );
}

fn paint_controls(p: &mut Painter<'_>, controls: &CanvasControls, theme: &RelationTheme) {
    paint_button(p, controls.zoom_out, "−", theme);
    paint_button(p, controls.zoom_in, "+", theme);
    paint_button(p, controls.fit, "适应画布", theme);
}

fn paint_badge(
    p: &mut Painter<'_>,
    at: (f32, f32),
    text: &str,
    font: Font,
    text_color: cpui::Color,
    fill: cpui::Color,
    border: cpui::Color,
) -> f32 {
    let width = p.measure(font, text);
    let rect = Rect::new(at.0, at.1, width + 20.0, 24.0);
    p.rounded(rect, 6.0, fill);
    let mut path = Path::new();
    path.rounded_rect(rect, 6.0);
    p.stroke_path(&path, StrokeStyle::new(1.0), border);
    p.text(font, (at.0 + 10.0, at.1 + 5.0), text, text_color);
    rect.w
}

fn detail_lines(node: &RelationNode) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(qq) = node.qq {
        lines.push(format!("QQ: {qq}"));
    }
    if let Some(group_id) = node.group_id {
        lines.push(format!("群号: {group_id}"));
    }
    if let Some(member_count) = node.member_count {
        lines.push(format!("成员数: {member_count}"));
    }
    if node.common_group_count > 0 {
        lines.push(format!("共同群: {}", node.common_group_count));
    }
    lines.push(format!("关联数: {}", node.value));
    if !node.role.trim().is_empty() {
        lines.push(format!("角色: {}", node.role));
    }
    lines
}

fn paint_hover_popup(
    painter: &mut Painter<'_>,
    state: &super::super::state::RelationNetworkState,
    theme: &RelationTheme,
    pointer: Vec2,
) {
    let Some(node_id) = state.hovered_node_id.as_deref() else {
        return;
    };
    let Some(node) = relation_node_by_id(&state.graph, node_id) else {
        return;
    };
    let (canvas_w, canvas_h) = painter.size();
    let lines = detail_lines(node);
    let popup_w = 280.0;
    let popup_h = (80.0 + lines.len() as f32 * 18.0 + 12.0).max(120.0);
    let mut popup_x = pointer.x + 18.0;
    let mut popup_y = pointer.y - 18.0;
    if popup_x + popup_w > canvas_w - 10.0 {
        popup_x = pointer.x - popup_w - 18.0;
    }
    if popup_y + popup_h > canvas_h - 10.0 {
        popup_y = canvas_h - popup_h - 10.0;
    }
    popup_x = popup_x.max(10.0);
    popup_y = popup_y.max(10.0);
    let rect = Rect::new(popup_x, popup_y, popup_w, popup_h);
    painter.rounded(
        Rect::new(popup_x, popup_y + 2.0, popup_w, popup_h),
        12.0,
        theme.shadow,
    );
    painter.rounded(rect, 12.0, theme.overlay_fill);
    let mut path = Path::new();
    path.rounded_rect(rect, 12.0);
    painter.stroke_path(&path, StrokeStyle::new(1.0), theme.overlay_border);
    let avatar = Rect::new(popup_x + 14.0, popup_y + 14.0, 48.0, 48.0);
    let radius = if node.kind == RelationNodeKind::Group {
        10.0
    } else {
        24.0
    };
    let node_color = rgb_color(node.color());
    painter.rounded(avatar, radius, node_color);
    let tag = if node.kind == RelationNodeKind::Group {
        "群"
    } else {
        "QQ"
    };
    let tag_font = Font::ui(13.0).bold();
    let tag_w = painter.measure(tag_font, tag);
    painter.text(
        tag_font,
        (avatar.x + (avatar.w - tag_w) * 0.5, avatar.y + 16.0),
        tag,
        cpui::Color::hex(0xffffff),
    );
    let name_font = Font::ui(13.0).bold();
    let name = fit_text(painter, name_font, &node.name, 190.0);
    painter.text(
        name_font,
        (popup_x + 72.0, popup_y + 17.0),
        name,
        theme.text,
    );
    painter.text(
        Font::ui(11.0),
        (popup_x + 72.0, popup_y + 38.0),
        node.kind.label(),
        theme.muted,
    );
    painter.line(
        (popup_x + 14.0, popup_y + 70.0),
        (popup_x + popup_w - 14.0, popup_y + 70.0),
        1.0,
        theme.border,
    );
    let mut line_y = popup_y + 80.0;
    for line in lines {
        let fitted = fit_text(painter, Font::ui(11.0), &line, popup_w - 28.0);
        painter.text(Font::ui(11.0), (popup_x + 14.0, line_y), fitted, theme.text);
        line_y += 18.0;
    }
}

fn paint_canvas(
    p: &mut Painter<'_>,
    state: &super::super::state::RelationNetworkState,
    theme: &RelationTheme,
    pointer: Option<Vec2>,
) {
    let (w, h) = p.size();
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let canvas = Rect::new(0.0, 0.0, w, h);
    p.rounded(canvas, 10.0, theme.border);
    p.rounded(
        Rect::new(1.0, 1.0, (w - 2.0).max(0.0), (h - 2.0).max(0.0)),
        9.0,
        theme.canvas,
    );
    let controls = CanvasControls::new(w, h);

    // 点阵网格：间距随缩放变化并受平移偏移。
    let spacing = (36.0 * state.canvas_zoom).clamp(18.0, 72.0);
    let offset_x = state.canvas_pan.x.rem_euclid(spacing);
    let offset_y = state.canvas_pan.y.rem_euclid(spacing);
    let mut gx = offset_x;
    while gx < w {
        let mut gy = offset_y;
        while gy < h {
            p.rect(Rect::new(gx - 0.8, gy - 0.8, 1.6, 1.6), theme.grid);
            gy += spacing;
        }
        gx += spacing;
    }

    let cache = &state.layout_cache;
    if cache.visible_ids.is_empty() {
        let font = Font::ui(14.0);
        let lines: [&str; 2] = if state.search_query.trim().is_empty() {
            ["暂无关系数据", "先加载群成员，或等待会话数据同步"]
        } else {
            ["没有匹配的节点", "请更换搜索关键词或显示选项"]
        };
        for (index, line) in lines.iter().enumerate() {
            let width = p.measure(font, line);
            p.text(
                font,
                ((w - width) * 0.5, h * 0.5 - 18.0 + index as f32 * 22.0),
                *line,
                theme.muted,
            );
        }
        paint_controls(p, &controls, theme);
        return;
    }

    let transform = RelationCanvasTransform::new(
        canvas,
        state.canvas_zoom,
        state.canvas_pan,
        relation_force_canvas_max_radius(state),
    );
    let performance = relation_performance_level(cache.visible_ids.len());
    let line_opacity = match performance.index {
        0 => 0.30,
        1 => 0.20,
        2 => 0.055,
        3 => 0.032,
        _ => 0.018,
    };
    for &link_index in &cache.visible_link_indices {
        let Some(link) = state.graph.links.get(link_index) else {
            continue;
        };
        let Some(source) = cache
            .unit_positions
            .get(&link.source)
            .copied()
            .map(|position| transform.position(position))
        else {
            continue;
        };
        let Some(target) = cache
            .unit_positions
            .get(&link.target)
            .copied()
            .map(|position| transform.position(position))
        else {
            continue;
        };
        let is_hovered_link = state
            .hovered_node_id
            .as_deref()
            .is_some_and(|hovered| link.source == hovered || link.target == hovered);
        let (width, color) = if is_hovered_link {
            (2.2, theme.edge_hover.alpha(0.75))
        } else if performance.index <= 1 {
            (1.0, theme.edge.alpha(line_opacity))
        } else {
            (0.8, theme.edge.alpha(line_opacity))
        };
        p.line((source.x, source.y), (target.x, target.y), width, color);
    }
    let drawn_links = cache.visible_link_indices.len();
    let has_multi_selection = !state.selected_node_ids.is_empty();
    let show_labels =
        state.effective_show_labels() && cache.visible_ids.len() <= state.render_setting.max_labels;
    for &node_index in &cache.visible_node_indices {
        let Some(node) = state.graph.nodes.get(node_index) else {
            continue;
        };
        let Some(position) = cache.unit_positions.get(&node.id).copied() else {
            continue;
        };
        let pos = transform.position(position);
        let is_selected = state.selected_node_id.as_deref() == Some(node.id.as_str());
        let is_multi_selected = state.selected_node_ids.contains(&node.id);
        let radius = node_screen_radius(state, node, performance);
        let color = rgb_color(node.color());
        let fill = if state.view_mode == RelationViewMode::MultiSelect
            && has_multi_selection
            && !is_multi_selected
        {
            color.alpha(0.48)
        } else {
            color
        };
        let (stroke_width, stroke_color) = if is_selected || is_multi_selected {
            (2.5, theme.node_outline)
        } else if node.kind == RelationNodeKind::Group {
            (
                (0.7 + f32::from(node.size_level)).min(2.5),
                theme.node_outline,
            )
        } else if node.kind == RelationNodeKind::Friend {
            (0.7, theme.node_outline)
        } else {
            (1.0, theme.canvas)
        };
        if performance.index <= 1 {
            let shadow_radius = radius + 1.5;
            p.rounded(
                Rect::new(
                    pos.x + 1.5 - shadow_radius,
                    pos.y + 2.0 - shadow_radius,
                    shadow_radius * 2.0,
                    shadow_radius * 2.0,
                ),
                shadow_radius,
                theme.shadow,
            );
        }
        // Painter 没有实心圆：方形 + 圆角半径 = 圆。
        p.rounded(
            Rect::new(pos.x - radius, pos.y - radius, radius * 2.0, radius * 2.0),
            radius,
            fill,
        );
        p.circle((pos.x, pos.y), radius, stroke_width, stroke_color);
        if show_labels {
            let label = if state.view_mode == RelationViewMode::MultiSelect && !is_multi_selected {
                ""
            } else {
                &node.name
            };
            if !label.is_empty() {
                let size = if performance.index == 0 { 11.0 } else { 10.0 };
                let font = Font::ui(size);
                let text = fit_text(p, font, label, 180.0);
                p.text(
                    font,
                    (pos.x + radius + 3.0, pos.y - size * 0.65),
                    text,
                    theme.canvas_text,
                );
            }
        }
    }

    // 左上统计徽标。
    let badge = format!(
        "显示 {} / {} 节点  ·  {} / {} 连线  ·  {}",
        cache.visible_ids.len(),
        state.graph.nodes.len(),
        drawn_links,
        state.graph.links.len(),
        performance.label
    );
    paint_badge(
        p,
        (12.0, 12.0),
        &badge,
        Font::ui(11.0),
        theme.muted,
        theme.overlay_fill,
        theme.overlay_border,
    );
    p.text(
        Font::ui(11.0),
        (14.0, h - 28.0),
        format!(
            "拖动画布  ·  滚轮缩放  ·  当前 {}%",
            (state.canvas_zoom * RELATION_LAYOUT_SCALE * 100.0).round() as i32
        ),
        theme.canvas_hint,
    );
    let indicator = match &state.view_mode {
        RelationViewMode::Focused(node_id) => relation_node_by_id(&state.graph, node_id)
            .map(|node| format!("一级关系网: {}（点击空白处返回）", node.name)),
        RelationViewMode::MultiSelectRelationship => {
            Some("多选关系网（点击空白处返回选择）".to_string())
        }
        RelationViewMode::Default | RelationViewMode::MultiSelect => None,
    };
    if let Some(text) = indicator {
        let font = Font::ui(11.0);
        let width = p.measure(font, &text);
        let rect = Rect::new((w - width - 28.0) * 0.5, 22.0, width + 28.0, 24.0);
        p.rounded(rect, 16.0, theme.success_fill);
        p.text(
            font,
            (rect.x + 14.0, rect.y + 5.0),
            text,
            theme.success_text,
        );
    }
    if drawn_links == 0 && cache.visible_ids.len() > 1 {
        let text = "当前筛选下没有可见连线";
        let font = Font::ui(11.0);
        let width = p.measure(font, text);
        p.text(font, ((w - width) * 0.5, 48.0), text, theme.canvas_hint);
    }
    paint_controls(p, &controls, theme);
    if let Some(pointer) = pointer {
        paint_hover_popup(p, state, theme, pointer);
    }
}
