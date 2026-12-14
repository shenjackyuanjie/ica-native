//! 关系网左侧栏：统计与加载进度、显示选项、搜索、群列表、当前视图详情与图例。

use super::super::interaction::{clear_relation_selection, handle_relation_node_click};
use super::super::layout::{RelationViewMode, relation_node_by_id};
use super::super::model::{RelationNode, RelationNodeKind, relation_group_color};
use super::super::state::RelationNetworkState;
use super::super::theme::{RelationTheme, rgb_color};
use super::super::{RELATION_BATCH_GROUPS, Relation, RelationAction};
use crate::model::Mode;
use cpui::{Rect, Ui};

pub fn show(ui: &mut Ui<'_>, relation: &mut Relation, theme: &RelationTheme) {
    ui.column()
        .w(284.0)
        .h_fill()
        .bg(theme.surface)
        .children(|ui| {
            ui.scroll()
                .fill()
                .gap(10.0)
                .px(14.0)
                .py(12.0)
                .children(|ui| {
                    stats_card(ui, relation, theme);
                    options_card(ui, relation, theme);
                    search_card(ui, relation, theme);
                    groups_card(ui, relation, theme);
                    current_view_card(ui, relation, theme);
                    legend_card(ui, theme);
                });
        });
}

fn card(ui: &mut Ui<'_>, theme: &RelationTheme, title: &str, add: impl FnOnce(&mut Ui<'_>)) {
    ui.column()
        .w_fill()
        .gap(6.0)
        .p(10.0)
        .rounded(8.0)
        .bg(theme.surface_alt)
        .children(|ui| {
            ui.text(title)
                .font_semibold()
                .text_size(14.0)
                .text_color(theme.text);
            ui.separator();
            add(ui);
        });
}

fn stat_box(ui: &mut Ui<'_>, label: &str, value: usize, theme: &RelationTheme) {
    ui.column()
        .w_fill()
        .items_center()
        .gap(1.0)
        .p(6.0)
        .rounded(6.0)
        .bg(theme.surface)
        .children(|ui| {
            ui.text(label).text_size(11.0).text_color(theme.muted);
            ui.text(value.to_string())
                .font_semibold()
                .text_size(18.0)
                .text_color(theme.text);
        });
}

fn stats_card(ui: &mut Ui<'_>, relation: &Relation, theme: &RelationTheme) {
    let counts = relation.state.graph.node_counts();
    let total_nodes = relation.state.graph.nodes.len();
    let total_links = relation.state.graph.links.len();
    let graph_loaded = relation.state.graph.loaded_group_count;
    let progress = relation.progress;
    let member = relation.member_progress;
    let notice = relation.notice.clone();
    let theme = *theme;
    card(ui, &theme, "数据统计", |ui| {
        ui.row().w_fill().gap(6.0).children(|ui| {
            stat_box(ui, "好友数", counts.friend, &theme);
            stat_box(ui, "群数", counts.group, &theme);
        });
        ui.row().w_fill().gap(6.0).children(|ui| {
            stat_box(ui, "总节点", total_nodes, &theme);
            stat_box(ui, "总边数", total_links, &theme);
        });
        ui.row().w_fill().gap(8.0).items_center().children(|ui| {
            ui.progress(f64::from(member.ratio)).w_fill();
            ui.text(format!("群成员 {} / {}", member.loaded, member.total))
                .text_size(11.0)
                .text_color(theme.muted);
        });
        let status = if progress.failed_groups > 0 {
            format!(
                "{} 加载中  ·  {} 等待中  ·  {} 失败",
                progress.loading_groups, progress.pending_groups, progress.failed_groups
            )
        } else {
            format!(
                "{} 加载中  ·  {} 等待中",
                progress.loading_groups, progress.pending_groups
            )
        };
        ui.text(status).text_size(11.0).text_color(theme.muted);
        if let Some(error) = progress.failed_error {
            ui.text(error).text_size(11.0).text_color(theme.warning);
        }
        if graph_loaded != progress.loaded_groups {
            ui.text("图谱将在下一批完成后刷新")
                .text_size(11.0)
                .text_color(theme.warning);
        }
        if !notice.is_empty() {
            ui.text(notice).text_size(11.0).text_color(theme.muted);
        }
    });
}

fn option_row(
    ui: &mut Ui<'_>,
    theme: &RelationTheme,
    kind: RelationNodeKind,
    enabled: &mut bool,
    count: usize,
) {
    let color = rgb_color(kind.color());
    ui.row().w_fill().gap(6.0).items_center().children(|ui| {
        ui.checkbox(enabled, "").aria_label(kind.label());
        ui.canvas(10.0, 10.0).pointer_events_none().paint(|p| {
            p.rounded(Rect::new(0.0, 0.0, 10.0, 10.0), 5.0, color);
        });
        ui.text(kind.label()).text_color(theme.text).w_fill();
        ui.text(count.to_string())
            .text_size(11.0)
            .text_color(theme.subtle);
    });
}

fn options_card(ui: &mut Ui<'_>, relation: &mut Relation, theme: &RelationTheme) {
    let counts = relation.state.graph.node_counts();
    let auto = relation.state.auto_hidden;
    let theme = *theme;
    card(ui, &theme, "显示选项", |ui| {
        let state = &mut relation.state;
        option_row(
            ui,
            &theme,
            RelationNodeKind::SelfUser,
            &mut state.options.show_self_user,
            counts.self_user,
        );
        option_row(
            ui,
            &theme,
            RelationNodeKind::Friend,
            &mut state.options.show_friends,
            counts.friend,
        );
        option_row(
            ui,
            &theme,
            RelationNodeKind::Acquaintance,
            &mut state.options.show_acquaintances,
            counts.acquaintance,
        );
        option_row(
            ui,
            &theme,
            RelationNodeKind::Stranger,
            &mut state.options.show_strangers,
            counts.stranger,
        );
        option_row(
            ui,
            &theme,
            RelationNodeKind::Group,
            &mut state.options.show_groups,
            counts.group,
        );
        ui.separator();
        ui.checkbox(&mut state.show_labels, "显示节点标签");
        let mut auto_hidden = Vec::new();
        if auto.labels && state.show_labels {
            auto_hidden.push("标签");
        }
        if auto.acquaintances && state.options.show_acquaintances {
            auto_hidden.push("共同群好友");
        }
        if auto.strangers && state.options.show_strangers {
            auto_hidden.push("仅同群");
        }
        if !auto_hidden.is_empty() {
            ui.text(format!("已按大图阈值自动隐藏：{}", auto_hidden.join("、")))
                .text_size(11.0)
                .text_color(theme.warning);
        }
    });
}

fn search_card(ui: &mut Ui<'_>, relation: &mut Relation, theme: &RelationTheme) {
    let theme = *theme;
    card(ui, &theme, "查找节点", |ui| {
        ui.text_input(&mut relation.state.search_query)
            .placeholder("昵称 / QQ / 群号")
            .aria_label("查找节点")
            .clearable()
            .w_fill();
    });
}

fn groups_card(ui: &mut Ui<'_>, relation: &mut Relation, theme: &RelationTheme) {
    let theme = *theme;
    let can_load = relation.mode == Mode::Live && relation.connected;
    let state_loading = relation.state.load_all_active;
    card(ui, &theme, "群列表", |ui| {
        ui.text_input(&mut relation.state.group_search_query)
            .placeholder("搜索群")
            .aria_label("搜索群")
            .clearable()
            .w_fill();
        let query = relation.state.group_search_query.trim().to_lowercase();
        let selected_id = relation.state.selected_node_id.clone();
        let mut clicked_node = None;
        ui.scroll().w_fill().h(220.0).gap(2.0).children(|ui| {
            let mut displayed = 0usize;
            for &node_index in &relation.state.graph.group_node_indices {
                let Some(node) = relation.state.graph.nodes.get(node_index) else {
                    continue;
                };
                if !node.matches_query(&query) {
                    continue;
                }
                displayed += 1;
                if displayed > 200 {
                    break;
                }
                let label = if let Some(member_count) = node.member_count {
                    format!("{}  ·  {member_count}", node.name)
                } else if node.value > 0 {
                    format!("{}  ·  {}", node.name, node.value)
                } else {
                    node.name.clone()
                };
                let selected = selected_id.as_deref() == Some(node.id.as_str());
                let button = ui.button(label.clone()).w_fill().small();
                let button = if selected {
                    button.primary()
                } else {
                    button.ghost()
                };
                if button.tooltip(label).clicked() {
                    clicked_node = Some(node.id.clone());
                }
            }
            if displayed == 0 {
                ui.column().w_fill().items_center().py(12.0).children(|ui| {
                    ui.text("没有匹配的群").text_color(theme.muted);
                });
            }
        });
        if let Some(node_id) = clicked_node {
            handle_relation_node_click(&mut relation.state, node_id);
        }
        ui.separator();
        ui.checkbox(
            &mut relation.state.include_unloaded_groups,
            "显示未加载成员的群",
        );
        ui.row().w_fill().gap(6.0).children(|ui| {
            if ui.button("应用范围").small().clicked() {
                relation.state.pending_action = Some(RelationAction::Rebuild);
            }
            if ui
                .button(format!("加载 {RELATION_BATCH_GROUPS} 个群"))
                .small()
                .disabled(!can_load || state_loading)
                .clicked()
            {
                relation.state.pending_action =
                    Some(RelationAction::LoadGroups(Some(RELATION_BATCH_GROUPS)));
            }
        });
        if !can_load {
            let hint = match relation.mode {
                Mode::ReadOnly => "只读历史库不能拉取群成员，仅展示已有会话。",
                Mode::Demo => "离线演示不连接 Bridge，仅展示示例会话。",
                Mode::Live if !relation.connected => "账号尚未完成登录确认，暂不能加载群成员。",
                Mode::Live => "",
            };
            if !hint.is_empty() {
                ui.text(hint).text_size(11.0).text_color(theme.muted);
            }
        }
    });
}

fn current_view_card(ui: &mut Ui<'_>, relation: &mut Relation, theme: &RelationTheme) {
    if relation.state.view_mode == RelationViewMode::Default
        && relation.state.selected_node_id.is_none()
    {
        return;
    }
    let theme = *theme;
    let mut clear = false;
    card(ui, &theme, "当前视图", |ui| {
        view_hint(ui, &relation.state, &theme);
        if ui.button("返回完整关系网").small().clicked() {
            clear = true;
        }
        if let Some(node_id) = &relation.state.selected_node_id
            && let Some(node) = relation_node_by_id(&relation.state.graph, node_id)
        {
            ui.separator();
            render_node_detail(ui, node, &theme);
        }
    });
    if clear {
        clear_relation_selection(&mut relation.state);
    }
}

fn view_hint(ui: &mut Ui<'_>, state: &RelationNetworkState, theme: &RelationTheme) {
    let text = match &state.view_mode {
        RelationViewMode::Focused(node_id) => relation_node_by_id(&state.graph, node_id)
            .map(|node| format!("一级关系网: {}", node.name)),
        RelationViewMode::MultiSelect => {
            Some(format!("已选择 {} 个节点", state.selected_node_ids.len()))
        }
        RelationViewMode::MultiSelectRelationship => Some(format!(
            "关系视图: {} 个节点",
            state.selected_node_ids.len()
        )),
        RelationViewMode::Default => None,
    };
    if let Some(text) = text {
        ui.text(text).text_size(12.0).text_color(theme.success_text);
    }
}

/// 节点详情：名称、类型、QQ/群号、成员数、共同群、关联数与角色。
pub fn render_node_detail(ui: &mut Ui<'_>, node: &RelationNode, theme: &RelationTheme) {
    ui.text(&node.name)
        .font_semibold()
        .text_color(theme.text)
        .truncate();
    ui.text(node.kind.label()).text_sm().text_color(theme.muted);
    if let Some(qq) = node.qq {
        ui.text(format!("QQ: {qq}"))
            .text_sm()
            .text_color(theme.text)
            .selectable();
    }
    if let Some(group_id) = node.group_id {
        ui.text(format!("群号: {group_id}"))
            .text_sm()
            .text_color(theme.text)
            .selectable();
    }
    if let Some(member_count) = node.member_count {
        ui.text(format!("成员数: {member_count}"))
            .text_sm()
            .text_color(theme.text);
    }
    if node.common_group_count > 0 {
        ui.text(format!("共同群: {}", node.common_group_count))
            .text_sm()
            .text_color(theme.text);
    }
    ui.text(format!("关联数: {}", node.value))
        .text_sm()
        .text_color(theme.text);
    if !node.role.trim().is_empty() {
        ui.text(format!("角色: {}", node.role))
            .text_sm()
            .text_color(theme.text);
    }
}

fn legend_card(ui: &mut Ui<'_>, theme: &RelationTheme) {
    let theme = *theme;
    card(ui, &theme, "节点大小说明", |ui| {
        for (label, radius, border, member_count) in [
            ("少量关联 (<10)", 5.0, 0.0, 5),
            ("数十 / 百人", 8.0, 2.0, 100),
            ("千人群", 11.0, 3.0, 1_000),
            ("万人群", 14.0, 4.0, 10_000),
        ] {
            ui.row().gap(6.0).items_center().children(|ui| {
                let color = rgb_color(relation_group_color(Some(member_count)));
                let outline = theme.node_outline;
                ui.canvas(32.0, 24.0).pointer_events_none().paint(|p| {
                    p.rounded(
                        Rect::new(16.0 - radius, 12.0 - radius, radius * 2.0, radius * 2.0),
                        radius,
                        color,
                    );
                    if border > 0.0 {
                        p.circle((16.0, 12.0), radius, border, outline);
                    }
                });
                ui.text(label).text_size(11.0).text_color(theme.muted);
            });
        }
    });
}
