//! QQ 关系网独立窗口装配：顶栏、侧栏与中央画布的布局，以及关闭快捷键。

pub mod canvas;
mod sidebar;

use super::theme::{RelationTheme, relation_performance_level};
use super::{Relation, RelationAction};
use crate::model::Mode;
use cpui::{Key, Ui};

pub fn show(ui: &mut Ui<'_>, relation: &mut Relation) {
    if ui.take_key(Key::Escape) {
        ui.close_window();
        return;
    }
    let cpui_theme = ui.theme();
    let theme = RelationTheme::from_theme(&cpui_theme);
    let theme = &theme;
    if relation.account.is_none()
        || (relation.progress.rooms_len == 0 && relation.state.graph.nodes.is_empty())
    {
        empty_state(ui, relation, theme);
        return;
    }
    ui.column().fill().bg(theme.page_bg).children(|ui| {
        header(ui, relation, theme);
        ui.row().w_fill().h(1.0).bg(theme.border);
        ui.row().fill().children(|ui| {
            sidebar::show(ui, relation, theme);
            ui.row().w(1.0).h_fill().bg(theme.border);
            ui.column().fill().p(12.0).children(|ui| {
                canvas::show(ui, relation, theme);
            });
        });
    });
}

fn empty_state(ui: &mut Ui<'_>, relation: &Relation, theme: &RelationTheme) {
    let hint = match relation.mode {
        Mode::Live if relation.connected => "正在等待会话数据同步，关系网会自动刷新。",
        Mode::Live => "请先连接并确认登录账号，关系网会自动刷新。",
        Mode::ReadOnly => "只读历史库没有可用的会话数据。",
        Mode::Demo => "离线演示没有可用的会话数据。",
    };
    ui.column()
        .fill()
        .bg(theme.page_bg)
        .center()
        .children(|ui| {
            ui.column()
                .w(460.0)
                .p(24.0)
                .gap(6.0)
                .items_center()
                .bg(theme.surface)
                .rounded(12.0)
                .children(|ui| {
                    ui.text("QQ 关系网暂不可用")
                        .font_semibold()
                        .text_size(18.0)
                        .text_color(theme.text);
                    ui.text(hint).text_sm().text_color(theme.muted);
                    if !relation.notice.is_empty() {
                        ui.text(&relation.notice).text_sm().text_color(theme.muted);
                    }
                });
        });
}

fn status_badge(ui: &mut Ui<'_>, text: &str, ok: bool, theme: &RelationTheme) {
    let (fill, fg) = if ok {
        (theme.success_fill, theme.success_text)
    } else {
        (theme.surface_alt, theme.muted)
    };
    ui.row()
        .px(10.0)
        .py(4.0)
        .rounded_full()
        .bg(fill)
        .gap(4.0)
        .items_center()
        .children(|ui| {
            ui.text("●").text_size(9.0).text_color(fg);
            ui.text(text).text_size(12.0).text_color(fg);
        });
}

fn header(ui: &mut Ui<'_>, relation: &mut Relation, theme: &RelationTheme) {
    let rooms_len = relation.progress.rooms_len;
    let node_count = relation.state.graph.nodes.len();
    let link_count = relation.state.graph.links.len();
    let performance = relation_performance_level(node_count);
    let can_load = relation.mode == Mode::Live && relation.connected;
    let loading_all = relation.state.load_all_active;
    let multi_label = match relation.state.view_mode {
        super::layout::RelationViewMode::MultiSelectRelationship => "退出关系视图",
        super::layout::RelationViewMode::MultiSelect => "查看关系",
        _ => "多选模式",
    };
    let connection_label = match relation.mode {
        Mode::Live if relation.connected => "已连接",
        Mode::Live => "等待连接",
        Mode::ReadOnly => "只读历史",
        Mode::Demo => "离线演示",
    };
    let owner = relation.owner_label.clone();
    ui.row()
        .w_fill()
        .h(66.0)
        .px(18.0)
        .py(10.0)
        .gap(10.0)
        .items_center()
        .bg(theme.surface)
        .children(|ui| {
            ui.column().gap(2.0).children(|ui| {
                ui.text("QQ 关系网可视化")
                    .font_semibold()
                    .text_size(18.0)
                    .text_color(theme.text);
                let mut subtitle =
                    format!("{rooms_len} 个会话  ·  {node_count} 个节点  ·  {link_count} 条连线");
                if !owner.is_empty() {
                    subtitle = format!("{owner}  ·  {subtitle}");
                }
                ui.text(subtitle)
                    .text_size(11.0)
                    .text_color(theme.muted)
                    .truncate();
            });
            ui.spacer();
            if loading_all {
                if ui.button("停止加载").small().outline().clicked() {
                    relation.state.pending_action = Some(RelationAction::StopLoad);
                }
            } else if ui
                .button("加载全部群成员")
                .small()
                .primary()
                .disabled(!can_load)
                .clicked()
            {
                relation.state.pending_action = Some(RelationAction::LoadGroups(None));
            }
            if ui.button("刷新").small().outline().clicked() {
                relation.state.pending_action = Some(RelationAction::Rebuild);
            }
            if ui.button(multi_label).small().outline().clicked() {
                super::interaction::toggle_relation_multi_select(&mut relation.state);
            }
            status_badge(ui, &format!("性能: {}", performance.label), true, theme);
            status_badge(
                ui,
                connection_label,
                relation.mode == Mode::Live && relation.connected,
                theme,
            );
        });
}
