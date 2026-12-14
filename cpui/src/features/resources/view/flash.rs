//! QQ 闪传 tab：分享链接输入、目录导航与文件列表。

use crate::features::resources::browse::{Owner, Query};
use crate::features::resources::{Action, Resources, owner_label};
use cpui::Ui;

/// 闪传分享链接、分享码或文件集 ID 的输入上限。
const MAX_INPUT: usize = 2048;

pub fn show(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    owner: Option<Owner>,
    accounts: &[(usize, String)],
    online: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    let busy = resources.browse.pending();
    let ready = online && owner.is_some() && !busy;
    open_row(ui, resources, owner, accounts, ready, busy, actions);
    if let Some(error) = &resources.browse.error {
        ui.text(error).text_sm().text_color(theme.danger);
    }
    if let Some(note) = &resources.browse.note {
        ui.text(note).text_sm().muted();
    }
    let Some(id) = resources.browse.fileset.clone() else {
        ui.text("还没有打开闪传目录。").text_sm().muted();
        return;
    };
    if resources.pending_flash.is_some() {
        ui.text("选择保存目录后开始下载…").text_sm().muted();
    }
    nav(ui, resources, &id, ready, actions);
    entries(ui, resources, &id, ready, actions);
}

fn open_row(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    owner: Option<Owner>,
    accounts: &[(usize, String)],
    ready: bool,
    busy: bool,
    actions: &mut Vec<Action>,
) {
    ui.text_input(&mut resources.browse.input)
        .placeholder("分享链接、分享码或文件集 ID")
        .aria_label("闪传分享链接或文件集 ID")
        .max_length(MAX_INPUT)
        .w_fill();
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let input = resources.browse.input.trim().to_owned();
        if ui
            .button("打开闪传")
            .primary()
            .small()
            .disabled(!ready || input.is_empty())
            .clicked()
        {
            actions.push(Action::Query(Query::Resolve(input)));
        }
        if let Some(label) = owner_label(owner, accounts) {
            ui.text(format!("查询账号：{label}")).text_sm().muted();
        }
        ui.spacer();
        if busy {
            ui.text("查询中…").text_sm().muted();
        }
    });
}

fn nav(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    id: &str,
    ready: bool,
    actions: &mut Vec<Action>,
) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let folder = resources
            .browse
            .folders
            .last()
            .map_or("根目录", |(_, name)| name.as_str())
            .to_owned();
        ui.text(format!("{folder} · {} 项", resources.browse.files.len()))
            .text_sm()
            .muted()
            .truncate();
        ui.spacer();
        if ui
            .button("下载当前目录")
            .primary()
            .small()
            .disabled(!ready || resources.browse.files.is_empty())
            .clicked()
        {
            // 目录项由 Bridge 递归展开，这里只把当前层条目原样交回去。
            let files = resources
                .browse
                .files
                .iter()
                .map(|file| file.wire_value())
                .collect();
            actions.push(Action::Flash {
                files,
                prefix: String::new(),
            });
        }
        let can_up = !resources.browse.folders.is_empty();
        if ui
            .button("上一级")
            .outline()
            .small()
            .disabled(!ready || !can_up)
            .clicked()
        {
            let mut folders = resources.browse.folders.clone();
            folders.pop();
            actions.push(Action::Query(Query::Directory {
                id: id.to_owned(),
                folders,
            }));
        }
        if ui
            .button("刷新目录")
            .ghost()
            .small()
            .disabled(!ready)
            .clicked()
        {
            actions.push(Action::Query(Query::Directory {
                id: id.to_owned(),
                folders: resources.browse.folders.clone(),
            }));
        }
    });
}

fn entries(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    id: &str,
    ready: bool,
    actions: &mut Vec<Action>,
) {
    ui.scroll().fill().gap(4).children(|ui| {
        if resources.browse.files.is_empty() {
            ui.text("当前目录为空。").text_sm().muted();
        }
        for file in &resources.browse.files {
            if file.is_dir {
                // Bridge 偶尔把父目录也列进来；已在路径上的目录不可再进入。
                let valid = !file.cli_fileid.is_empty()
                    && !resources
                        .browse
                        .folders
                        .iter()
                        .any(|(id, _)| id == &file.cli_fileid);
                if ui
                    .button(format!("目录 › {}", file.name))
                    .ghost()
                    .small()
                    .w_fill()
                    .disabled(!ready || !valid)
                    .clicked()
                {
                    let mut folders = resources.browse.folders.clone();
                    folders.push((file.cli_fileid.clone(), file.name.clone()));
                    actions.push(Action::Query(Query::Directory {
                        id: id.to_owned(),
                        folders,
                    }));
                }
            } else {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(format!("文件 · {}{}", file.name, file.size_text()))
                        .text_sm()
                        .truncate();
                    ui.spacer();
                    if ui
                        .button("下载")
                        .outline()
                        .small()
                        .disabled(!ready)
                        .clicked()
                    {
                        actions.push(Action::Flash {
                            files: vec![file.wire_value()],
                            prefix: String::new(),
                        });
                    }
                });
            }
        }
    });
}
