//! 收藏分组管理。

use crate::features::resources::Action;
use crate::features::resources::browse::favorites::{FavoriteWrite, GROUP_NAME_MAX};
use crate::features::resources::browse::{Browser, Query};
use cpui::Ui;

pub fn show(ui: &mut Ui<'_>, browse: &mut Browser, ready: bool, actions: &mut Vec<Action>) {
    let catalog = &mut browse.catalog;
    let theme = ui.theme();
    ui.column()
        .fill()
        .p(10)
        .gap(8)
        .rounded(10)
        .bg(theme.surface)
        .border(1, theme.border)
        .children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.heading("收藏分组").w_fill().truncate();
                read_button(ui, ready, actions);
                if ui.button("返回收藏").ghost().small().clicked() {
                    catalog.manage_groups = false;
                    catalog.confirm_group_delete = None;
                }
            });
            if let Some(error) = &catalog.group_error {
                ui.text(error)
                    .text_sm()
                    .text_color(theme.danger)
                    .w_fill()
                    .line_clamp(3)
                    .tooltip(error);
            }
            if let Some(id) = catalog.confirm_group_delete {
                let name = catalog
                    .groups
                    .iter()
                    .find(|group| group.id == id)
                    .map_or("此分组", |group| group.name.as_str());
                ui.text(format!(
                    "确认删除分组“{name}”？不会提交收藏条目的删除请求。"
                ))
                .text_sm()
                .text_color(theme.danger)
                .w_fill()
                .line_clamp(2);
                ui.row().w_fill().gap(6).children(|ui| {
                    if ui.button("取消").ghost().small().clicked() {
                        catalog.confirm_group_delete = None;
                    }
                    if ui
                        .button("确认删除分组")
                        .danger()
                        .small()
                        .disabled(!ready)
                        .clicked()
                    {
                        actions.push(Action::Query(Query::FavoriteWrite(
                            FavoriteWrite::DeleteGroup(id),
                        )));
                    }
                });
            } else {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let renaming = catalog.group_edit.is_some();
                    ui.text_input(&mut catalog.group_name)
                        .w_fill()
                        .max_length(GROUP_NAME_MAX)
                        .placeholder(if renaming {
                            "输入新名称"
                        } else {
                            "输入新分组名称"
                        })
                        .aria_label("收藏分组名称")
                        .disabled(!ready);
                    if ui
                        .button(if renaming {
                            "保存名称"
                        } else {
                            "创建分组"
                        })
                        .primary()
                        .small()
                        .disabled(!ready || catalog.group_name.trim().is_empty())
                        .clicked()
                    {
                        actions.push(Action::Query(Query::FavoriteWrite(
                            FavoriteWrite::SaveGroup {
                                id: catalog.group_edit,
                                name: catalog.group_name.clone(),
                            },
                        )));
                    }
                    if renaming
                        && ui
                            .button("取消重命名")
                            .ghost()
                            .small()
                            .disabled(!ready)
                            .clicked()
                    {
                        catalog.group_edit = None;
                        catalog.group_name.clear();
                    }
                });
            }
            ui.scroll().fill().gap(4).children(|ui| {
                if catalog.groups.is_empty() {
                    ui.text(if catalog.groups_loaded {
                        "还没有自定义分组"
                    } else {
                        "尚未确认分组列表"
                    })
                    .text_sm()
                    .muted()
                    .w_fill();
                }
                for group in &catalog.groups {
                    ui.key(group.id, |ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(&group.name).w_fill().truncate();
                            let editable = ready
                                && catalog.groups_loaded
                                && catalog.confirm_group_delete.is_none();
                            if ui
                                .button("重命名")
                                .ghost()
                                .small()
                                .aria_label(format!("重命名分组：{}", group.name))
                                .disabled(!editable)
                                .clicked()
                            {
                                catalog.group_edit = Some(group.id);
                                catalog.group_name = group.name.clone();
                            }
                            if ui
                                .button("删除分组")
                                .outline()
                                .small()
                                .aria_label(format!("删除分组：{}", group.name))
                                .disabled(!editable)
                                .clicked()
                            {
                                catalog.confirm_group_delete = Some(group.id);
                            }
                        });
                    });
                }
            });
        });
}

pub fn read_button(ui: &mut Ui<'_>, ready: bool, actions: &mut Vec<Action>) {
    if ui
        .button("读取分组")
        .outline()
        .small()
        .disabled(!ready)
        .clicked()
    {
        actions.push(Action::Query(Query::FavoriteGroups));
    }
}
