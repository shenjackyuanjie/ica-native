//! 本地贴图、漫游表情与在线搜索面板：仿 Electron 侧边栏，纯图片网格配合右侧竖排分类栏。

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use cpui::{Align, Bitmap, Color, FileDialog, FileDialogOutcome, IconName, Key, Response, Ui};
use serde_json::json;

use crate::chat::composer::Draft;
use crate::chat::composer::stickers::{EXTENSIONS, RemoteSticker, StickerHub, stickers_dir};
use crate::ica::IcaCommand;

const RAIL_WIDTH: f32 = 32.0;

pub fn trigger_import(ui: &mut Ui<'_>, hub: &mut StickerHub) {
    hub.importing = true;
    ui.show_file_dialog(
        "sticker-import-files",
        FileDialog::open_files()
            .title("选择贴图图片")
            .filter("图片", EXTENSIONS),
    );
}

pub fn handle_import_dialog(ui: &mut Ui<'_>, hub: &mut StickerHub) {
    if !hub.importing {
        return;
    }
    match ui.file_dialog_outcome("sticker-import-files") {
        Some(FileDialogOutcome::Chosen(paths)) => {
            hub.importing = false;
            match hub.import_files(paths) {
                Ok(n) => {
                    ui.toast(format!("已导入 {n} 张本地贴图")).success();
                }
                Err(e) => {
                    ui.toast(e).warning();
                }
            }
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            hub.importing = false;
        }
        Some(_) | None => {}
    }
}

pub fn drain_notice(ui: &mut Ui<'_>, hub: &mut StickerHub) {
    if let Some(notice) = hub.notice.take() {
        ui.toast(notice);
    }
}

pub fn grid_metrics(available_width: f32, bottom: bool) -> (usize, f32) {
    let gap = 4.0;
    let inner = (available_width - 16.0).max(160.0);
    let cols = if bottom {
        ((inner + gap) / 76.0).floor().max(3.0) as usize
    } else {
        4
    };
    let side = ((inner - gap * cols.saturating_sub(1) as f32) / cols as f32).clamp(48.0, 128.0);
    (cols, side)
}

pub fn image_tile(ui: &mut Ui<'_>, bitmap: &Bitmap, side: f32, label: &str) -> Response {
    let t = ui.theme();
    let pad = 4.0;
    let inner = (side - pad * 2.0).max(16.0);
    let (w, h) = bitmap.size();
    let scale = inner / w.max(h).max(1) as f32;
    let dw = (w as f32 * scale).max(1.0);
    let dh = (h as f32 * scale).max(1.0);
    let clear = Color::hex(0).alpha(0.0);
    ui.stack()
        .size(side, side)
        .center()
        .rounded_md()
        .border(1, clear)
        .hover(|s| s.bg(t.muted).border(1, t.border_strong))
        .active(|s| s.bg(t.accent.alpha(0.14)).border(1, t.accent.alpha(0.6)))
        .children(|ui| {
            ui.image(bitmap).size(dw, dh).alt(label);
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .aria_label(label)
                .tooltip(label)
                .response()
        })
}

fn fallback_tile(ui: &mut Ui<'_>, side: f32, label: &str) -> Response {
    let t = ui.theme();
    let clear = Color::hex(0).alpha(0.0);
    ui.stack()
        .size(side, side)
        .center()
        .rounded_md()
        .bg(t.muted.alpha(0.5))
        .border(1, clear)
        .hover(|s| s.bg(t.muted).border(1, t.border_strong))
        .children(|ui| {
            ui.column().w(side - 8.0).center().gap(2).children(|ui| {
                ui.icon(IconName::Image)
                    .size(20)
                    .text_color(t.muted_foreground);
                ui.text(label)
                    .text_size(11)
                    .muted()
                    .truncate()
                    .w_fill()
                    .text_align(Align::Center);
            });
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .aria_label(label)
                .tooltip(label)
                .response()
        })
}

fn create_category_bar(ui: &mut Ui<'_>, hub: &mut StickerHub) {
    if !hub.creating_category {
        return;
    }
    let t = ui.theme();
    let mut submit = false;
    let mut cancel = false;
    ui.row()
        .w_fill()
        .px(8)
        .py(6)
        .gap(4)
        .items_center()
        .bg(t.surface)
        .children(|ui| {
            let inp = ui
                .text_input(&mut hub.new_category)
                .placeholder("新建分类名称")
                .aria_label("新建贴图分类")
                .w_fill()
                .response();
            if inp.focused() && ui.key_pressed(Key::Escape) && ui.take_key(Key::Escape) {
                cancel = true;
            }
            if inp.submitted() && !hub.new_category.trim().is_empty() {
                submit = true;
            }
            if ui
                .button("创建")
                .primary()
                .small()
                .disabled(hub.new_category.trim().is_empty())
                .clicked()
            {
                submit = true;
            }
            if ui
                .button("取消")
                .ghost()
                .small()
                .icon(IconName::Close)
                .icon_only()
                .tooltip("取消")
                .clicked()
            {
                cancel = true;
            }
        });
    ui.row().w_fill().h(1).bg(t.border);
    if cancel {
        hub.new_category.clear();
        hub.creating_category = false;
    } else if submit {
        let name = hub.new_category.trim().to_owned();
        match hub.create_category(&name) {
            Ok(()) => {
                hub.new_category.clear();
                hub.creating_category = false;
                ui.toast(format!("已创建分类：{name}")).success();
            }
            Err(e) => {
                ui.toast(e).warning();
            }
        }
    }
}

pub fn show_local_stickers(
    ui: &mut Ui<'_>,
    hub: &mut StickerHub,
    draft: &mut Draft,
    bottom: bool,
    sidebar_bg: Color,
) -> bool {
    hub.ensure_loaded();
    hub.poll();
    handle_import_dialog(ui, hub);
    drain_notice(ui, hub);

    let mut picked: Option<PathBuf> = None;
    let mut delete_rel: Option<String> = None;
    let mut move_target: Option<(String, String)> = None;
    let mut request_import = false;
    let mut request_new_cat = false;
    let mut request_reload = false;
    let mut open_folder_dir: Option<PathBuf> = None;

    create_category_bar(ui, hub);

    let cats = hub.categories.clone();
    let sel_cat = hub.selected_category.clone();
    let sort = hub.sticker_sort;
    let visible = hub.picker_items(sort);
    let root_dir = hub.dir.clone().or_else(stickers_dir);

    let render_grid = |ui: &mut Ui<'_>,
                       picked: &mut Option<PathBuf>,
                       move_target: &mut Option<(String, String)>,
                       delete_rel: &mut Option<String>,
                       request_import: &mut bool,
                       request_new_cat: &mut bool,
                       open_folder_dir: &mut Option<PathBuf>| {
        if visible.is_empty() {
            let muted_fg = ui.theme().muted_foreground;
            ui.column().fill().center().gap(10).p(16).children(|ui| {
                ui.icon(IconName::Image).size(32).text_color(muted_fg);
                ui.text("当前分类暂无贴图").text_sm().muted();
                ui.row().gap(6).children(|ui| {
                    if ui
                        .button("导入贴图")
                        .icon(IconName::Plus)
                        .small()
                        .outline()
                        .clicked()
                    {
                        *request_import = true;
                    }
                    if let Some(dir) = &root_dir {
                        let target = if sel_cat.is_empty() {
                            dir.clone()
                        } else {
                            dir.join(&sel_cat)
                        };
                        if ui
                            .button("打开目录")
                            .icon(IconName::FolderOpen)
                            .small()
                            .ghost()
                            .clicked()
                        {
                            *open_folder_dir = Some(target);
                        }
                    }
                });
            });
            return;
        }
        let avail = ui.available_width();
        let (cols, side) = grid_metrics(avail, bottom);
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().p(6).gap(4).children(|ui| {
                for row in visible.chunks(cols) {
                    ui.row().w_fill().gap(4).children(|ui| {
                        for item in row {
                            ui.key(("local-sticker", &item.rel_path), |ui| {
                                let hit = if let Some(bitmap) = &item.thumb {
                                    image_tile(ui, bitmap, side, &item.name)
                                } else {
                                    fallback_tile(ui, side, &item.name)
                                };
                                if hit.clicked() {
                                    *picked = Some(item.full_path.clone());
                                }
                                ui.context_menu(&hit).children(|ui| {
                                    if ui.menu_item("发送到草稿").icon(IconName::Send).clicked()
                                    {
                                        *picked = Some(item.full_path.clone());
                                    }
                                    ui.submenu("移动到分类").children(|ui| {
                                        if !item.category.is_empty()
                                            && ui.menu_item("默认").icon(IconName::Folder).clicked()
                                        {
                                            *move_target =
                                                Some((item.rel_path.clone(), String::new()));
                                        }
                                        for cat in &cats {
                                            if *cat != item.category
                                                && ui
                                                    .menu_item(cat)
                                                    .icon(IconName::Folder)
                                                    .clicked()
                                            {
                                                *move_target =
                                                    Some((item.rel_path.clone(), cat.clone()));
                                            }
                                        }
                                        if !cats.is_empty() || !item.category.is_empty() {
                                            ui.menu_separator();
                                        }
                                        if ui
                                            .menu_item("新建分类…")
                                            .icon(IconName::FolderPlus)
                                            .clicked()
                                        {
                                            *request_new_cat = true;
                                        }
                                    });
                                    ui.menu_separator();
                                    if ui
                                        .menu_item("删除贴图")
                                        .icon(IconName::Trash)
                                        .danger()
                                        .clicked()
                                    {
                                        *delete_rel = Some(item.rel_path.clone());
                                    }
                                });
                            });
                        }
                    });
                }
            });
        });
    };

    if bottom {
        ui.column().fill().children(|ui| {
            ui.column().fill().children(|ui| {
                render_grid(
                    ui,
                    &mut picked,
                    &mut move_target,
                    &mut delete_rel,
                    &mut request_import,
                    &mut request_new_cat,
                    &mut open_folder_dir,
                );
            });
            category_bar_horizontal(
                ui,
                hub,
                sidebar_bg,
                &mut request_import,
                &mut request_new_cat,
                &mut request_reload,
                &mut open_folder_dir,
            );
        });
    } else {
        ui.row().fill().children(|ui| {
            ui.column().fill().children(|ui| {
                render_grid(
                    ui,
                    &mut picked,
                    &mut move_target,
                    &mut delete_rel,
                    &mut request_import,
                    &mut request_new_cat,
                    &mut open_folder_dir,
                );
            });
            category_rail_vertical(
                ui,
                hub,
                sidebar_bg,
                &mut request_import,
                &mut request_new_cat,
                &mut request_reload,
                &mut open_folder_dir,
            );
        });
    }

    if request_import {
        trigger_import(ui, hub);
    }
    if request_new_cat {
        hub.creating_category = true;
    }
    if request_reload {
        hub.reload();
    }
    if let Some(dir) = open_folder_dir {
        crate::media::transfers::open_path_externally(&dir);
    }

    let mut attached = false;
    if let Some(path) = picked {
        match fs::read(&path) {
            Ok(bytes) => {
                // 贴图库的图按表情通道发送。
                let res = draft
                    .attachments
                    .append_stickers(std::iter::once(Arc::from(bytes)));
                attached = res.is_ok();
                draft.attached(ui, res);
            }
            Err(_) => {
                ui.toast("读取贴图文件失败").warning();
            }
        }
    }
    if let Some((rel, target)) = move_target {
        match hub.move_local(&rel, &target) {
            Ok(()) => {
                let label = if target.is_empty() { "默认" } else { &target };
                ui.toast(format!("已移动到「{label}」")).success();
            }
            Err(e) => {
                ui.toast(e).warning();
            }
        }
    }
    if let Some(rel) = delete_rel {
        match hub.delete_local(&rel) {
            Ok(()) => {
                ui.toast("已删除贴图").success();
            }
            Err(e) => {
                ui.toast(e).warning();
            }
        }
    }
    attached
}

fn vertical_label(label: &str) -> Vec<String> {
    let chars: Vec<char> = label.chars().collect();
    if chars.len() > 8 {
        chars
            .into_iter()
            .take(7)
            .map(|c| c.to_string())
            .chain(std::iter::once("…".to_owned()))
            .collect()
    } else {
        chars.into_iter().map(|c| c.to_string()).collect()
    }
}

fn category_rail_vertical(
    ui: &mut Ui<'_>,
    hub: &mut StickerHub,
    sidebar_bg: Color,
    request_import: &mut bool,
    request_new_cat: &mut bool,
    request_reload: &mut bool,
    open_folder_dir: &mut Option<PathBuf>,
) {
    let t = ui.theme();
    let cats = hub.categories.clone();
    let root_dir = hub.dir.clone().or_else(stickers_dir);
    let mut selected: Option<String> = None;

    ui.column().w(1).h_fill().bg(t.border);
    ui.column()
        .w(RAIL_WIDTH)
        .h_fill()
        .bg(sidebar_bg)
        .children(|ui| {
            ui.scroll().fill().children(|ui| {
                ui.column()
                    .w_fill()
                    .py(4)
                    .gap(2)
                    .items_center()
                    .children(|ui| {
                        let entries = std::iter::once((String::new(), "默认".to_owned()))
                            .chain(cats.iter().map(|c| (c.clone(), c.clone())));
                        for (key, label) in entries {
                            let active = hub.selected_category == key;
                            let fg = if active { t.accent } else { t.muted_foreground };
                            let pieces = vertical_label(&label);
                            ui.key(("sticker-cat-v", &key), |ui| {
                                let hit = ui
                                    .stack()
                                    .w_fill()
                                    .py(8)
                                    .center()
                                    .when(active, |c| c.bg(t.accent.alpha(0.12)))
                                    .hover(|s| s.bg(t.muted))
                                    .children(|ui| {
                                        if active {
                                            ui.row()
                                                .absolute()
                                                .left(0)
                                                .top(4)
                                                .bottom(4)
                                                .w(2)
                                                .bg(t.accent);
                                        }
                                        ui.column().items_center().gap(0).children(|ui| {
                                            for ch in &pieces {
                                                ui.text(ch)
                                                    .text_size(12)
                                                    .text_color(fg)
                                                    .when(active, |el| el.font_semibold());
                                            }
                                        });
                                        ui.button("")
                                            .link()
                                            .absolute()
                                            .inset(0)
                                            .aria_label(&label)
                                            .tooltip(&label)
                                            .response()
                                    });
                                if hit.clicked() {
                                    selected = Some(key.clone());
                                }
                                ui.context_menu(&hit).children(|ui| {
                                    if ui
                                        .menu_item("在此分类导入贴图…")
                                        .icon(IconName::Plus)
                                        .clicked()
                                    {
                                        selected = Some(key.clone());
                                        *request_import = true;
                                    }
                                    if let Some(root) = &root_dir {
                                        let dir = if key.is_empty() {
                                            root.clone()
                                        } else {
                                            root.join(&key)
                                        };
                                        if ui
                                            .menu_item("打开目录")
                                            .icon(IconName::FolderOpen)
                                            .clicked()
                                        {
                                            *open_folder_dir = Some(dir);
                                        }
                                    }
                                    ui.menu_separator();
                                    if ui
                                        .menu_item("新建分类…")
                                        .icon(IconName::FolderPlus)
                                        .clicked()
                                    {
                                        *request_new_cat = true;
                                    }
                                    if ui.menu_item("刷新").icon(IconName::Refresh).clicked() {
                                        *request_reload = true;
                                    }
                                });
                            });
                        }
                    });
            });
            ui.row().w_fill().h(1).bg(t.border);
            ui.row().w_fill().h(30).center().children(|ui| {
                if ui
                    .button("新建分类")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .icon_only()
                    .tooltip("新建分类")
                    .clicked()
                {
                    *request_new_cat = true;
                }
            });
        });

    if let Some(cat) = selected {
        hub.selected_category = cat;
    }
}

fn category_bar_horizontal(
    ui: &mut Ui<'_>,
    hub: &mut StickerHub,
    sidebar_bg: Color,
    request_import: &mut bool,
    request_new_cat: &mut bool,
    request_reload: &mut bool,
    open_folder_dir: &mut Option<PathBuf>,
) {
    let t = ui.theme();
    let cats = hub.categories.clone();
    let root_dir = hub.dir.clone().or_else(stickers_dir);
    let mut selected: Option<String> = None;

    ui.row().w_fill().h(1).bg(t.border);
    ui.flow()
        .w_fill()
        .px(6)
        .py(4)
        .gap(4)
        .items_center()
        .bg(sidebar_bg)
        .children(|ui| {
            let entries = std::iter::once((String::new(), "默认".to_owned()))
                .chain(cats.iter().map(|c| (c.clone(), c.clone())));
            for (key, label) in entries {
                let active = hub.selected_category == key;
                ui.key(("sticker-cat-h", &key), |ui| {
                    let hit = ui
                        .button(&label)
                        .small()
                        .when(active, |b| b.primary())
                        .when(!active, |b| b.ghost())
                        .response();
                    if hit.clicked() {
                        selected = Some(key.clone());
                    }
                    ui.context_menu(&hit).children(|ui| {
                        if ui
                            .menu_item("在此分类导入贴图…")
                            .icon(IconName::Plus)
                            .clicked()
                        {
                            selected = Some(key.clone());
                            *request_import = true;
                        }
                        if let Some(root) = &root_dir {
                            let dir = if key.is_empty() {
                                root.clone()
                            } else {
                                root.join(&key)
                            };
                            if ui
                                .menu_item("打开目录")
                                .icon(IconName::FolderOpen)
                                .clicked()
                            {
                                *open_folder_dir = Some(dir);
                            }
                        }
                        ui.menu_separator();
                        if ui
                            .menu_item("新建分类…")
                            .icon(IconName::FolderPlus)
                            .clicked()
                        {
                            *request_new_cat = true;
                        }
                        if ui.menu_item("刷新").icon(IconName::Refresh).clicked() {
                            *request_reload = true;
                        }
                    });
                });
            }
            if ui
                .button("新建分类")
                .ghost()
                .small()
                .icon(IconName::Plus)
                .icon_only()
                .tooltip("新建分类")
                .clicked()
            {
                *request_new_cat = true;
            }
        });

    if let Some(cat) = selected {
        hub.selected_category = cat;
    }
}

fn remote_placeholder_tile(
    ui: &mut Ui<'_>,
    item: &RemoteSticker,
    side: f32,
    index: usize,
) -> Response {
    let t = ui.theme();
    let clear = Color::hex(0).alpha(0.0);
    let label = if item.loading {
        format!("加载中 #{}", index + 1)
    } else {
        format!("载入 #{}", index + 1)
    };
    ui.stack()
        .size(side, side)
        .center()
        .rounded_md()
        .bg(t.muted.alpha(0.55))
        .border(1, clear)
        .hover(|s| s.bg(t.muted).border(1, t.border_strong))
        .children(|ui| {
            ui.column().center().gap(2).children(|ui| {
                ui.icon(if item.loading {
                    IconName::Refresh
                } else {
                    IconName::Download
                })
                .size(18)
                .text_color(t.muted_foreground);
                ui.text(if item.loading {
                    "加载…".to_owned()
                } else {
                    format!("#{}", index + 1)
                })
                .text_size(11)
                .muted();
            });
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .disabled(item.loading)
                .aria_label(&label)
                .tooltip(&label)
                .response()
        })
}

pub fn show_roaming_or_online(
    ui: &mut Ui<'_>,
    hub: &mut StickerHub,
    draft: &mut Draft,
    online_uid: Option<i64>,
    is_online_search: bool,
    bottom: bool,
    pending_cmd: &mut Option<(Option<i64>, IcaCommand)>,
) -> bool {
    hub.poll();
    drain_notice(ui, hub);
    let mut attached = false;
    let mut download_url: Option<String> = None;
    let mut attach_bytes: Option<Arc<[u8]>> = None;
    let mut save_bytes: Option<(String, Arc<[u8]>)> = None;

    if is_online_search {
        let mut search_now = false;
        let mut load_more = false;
        let border = ui.theme().border;
        ui.row()
            .w_fill()
            .px(8)
            .py(6)
            .gap(4)
            .items_center()
            .children(|ui| {
                let inp = ui
                    .text_input(&mut hub.online_query)
                    .placeholder("输入关键词搜索在线表情")
                    .aria_label("搜索在线表情")
                    .clearable()
                    .w_fill()
                    .response();
                if (inp.submitted()
                    || ui
                        .button("搜索")
                        .icon(IconName::Search)
                        .primary()
                        .small()
                        .clicked())
                    && !hub.online_query.trim().is_empty()
                {
                    search_now = true;
                }
            });
        ui.row().w_fill().h(1).bg(border);
        if search_now {
            if let Some(uid) = online_uid {
                hub.online_cursor.clear();
                hub.online_loading = true;
                *pending_cmd = Some((
                    Some(uid),
                    IcaCommand::SocketApiCall {
                        event: "searchEmoticons".into(),
                        args: vec![json!(hub.online_query.trim()), json!("")],
                        expect_ack: true,
                    },
                ));
            } else {
                ui.toast("需要连接 Bridge 才能搜索在线表情").warning();
            }
        }
        if !hub.online_next_cursor.is_empty() && !hub.online_loading {
            load_more = true;
        }
        let items = &hub.online_results;
        if items.is_empty() {
            let muted_fg = ui.theme().muted_foreground;
            ui.column().fill().center().gap(8).p(16).children(|ui| {
                ui.icon(IconName::Search).size(28).text_color(muted_fg);
                ui.text(if hub.online_loading {
                    "正在搜索…"
                } else {
                    "输入关键词搜索 QQ 在线表情"
                })
                .text_sm()
                .muted();
            });
            return false;
        }
        let avail = ui.available_width();
        let (cols, side) = grid_metrics(avail, bottom);
        let mut clicked_more = false;
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().p(6).gap(4).children(|ui| {
                render_remote_grid(
                    ui,
                    items,
                    true,
                    cols,
                    side,
                    &mut download_url,
                    &mut attach_bytes,
                    &mut save_bytes,
                );
                if load_more && ui.button("加载更多").outline().small().w_fill().clicked() {
                    clicked_more = true;
                }
            });
        });
        if clicked_more && let Some(uid) = online_uid {
            let cursor = hub.online_next_cursor.clone();
            hub.online_cursor = cursor.clone();
            hub.online_loading = true;
            *pending_cmd = Some((
                Some(uid),
                IcaCommand::SocketApiCall {
                    event: "searchEmoticons".into(),
                    args: vec![json!(hub.online_query.trim()), json!(cursor)],
                    expect_ack: true,
                },
            ));
        }
    } else {
        let border = ui.theme().border;
        ui.row()
            .w_fill()
            .px(8)
            .py(6)
            .gap(6)
            .items_center()
            .children(|ui| {
                ui.text(format_args!("共 {} 张", hub.roaming.len()))
                    .text_sm()
                    .muted();
                ui.spacer();
                if ui
                    .button(if hub.roaming_loading {
                        "拉取中…"
                    } else {
                        "刷新"
                    })
                    .icon(IconName::Refresh)
                    .ghost()
                    .small()
                    .disabled(hub.roaming_loading || online_uid.is_none())
                    .clicked()
                {
                    hub.roaming_loading = true;
                    *pending_cmd = Some((
                        online_uid,
                        IcaCommand::SocketApiCall {
                            event: "getRoamingStamp".into(),
                            args: vec![json!(false)],
                            expect_ack: true,
                        },
                    ));
                }
            });
        ui.row().w_fill().h(1).bg(border);
        let items = &hub.roaming;
        if items.is_empty() {
            let muted_fg = ui.theme().muted_foreground;
            ui.column().fill().center().gap(10).p(16).children(|ui| {
                ui.icon(IconName::Globe).size(28).text_color(muted_fg);
                ui.text(if hub.roaming_loading {
                    "正在拉取漫游表情…"
                } else {
                    "暂无漫游表情"
                })
                .text_sm()
                .muted();
                if ui
                    .button("拉取漫游表情")
                    .outline()
                    .small()
                    .disabled(hub.roaming_loading || online_uid.is_none())
                    .clicked()
                {
                    hub.roaming_loading = true;
                    *pending_cmd = Some((
                        online_uid,
                        IcaCommand::SocketApiCall {
                            event: "getRoamingStamp".into(),
                            args: vec![json!(false)],
                            expect_ack: true,
                        },
                    ));
                }
            });
            return false;
        }
        let avail = ui.available_width();
        let (cols, side) = grid_metrics(avail, bottom);
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().p(6).gap(4).children(|ui| {
                render_remote_grid(
                    ui,
                    items,
                    false,
                    cols,
                    side,
                    &mut download_url,
                    &mut attach_bytes,
                    &mut save_bytes,
                );
            });
        });
    }

    if let Some(url) = download_url {
        hub.fetch_remote(ui, &url);
    }
    if let Some(bytes) = attach_bytes {
        // 贴图库的图按表情通道发送。
        let res = draft.attachments.append_stickers(std::iter::once(bytes));
        attached = res.is_ok();
        draft.attached(ui, res);
    }
    if let Some((name, bytes)) = save_bytes {
        hub.ensure_loaded();
        if let Some(root) = hub.dir.clone().or_else(stickers_dir) {
            let _ = fs::create_dir_all(&root);
            if fs::write(root.join(name), &bytes).is_ok() {
                hub.reload();
                ui.toast("已保存到本地贴图").success();
            } else {
                ui.toast("保存失败").warning();
            }
        }
    }
    attached
}

#[allow(clippy::too_many_arguments)]
fn render_remote_grid(
    ui: &mut Ui<'_>,
    items: &[RemoteSticker],
    is_online_search: bool,
    cols: usize,
    side: f32,
    download_url: &mut Option<String>,
    attach_bytes: &mut Option<Arc<[u8]>>,
    save_bytes: &mut Option<(String, Arc<[u8]>)>,
) {
    let mut index = 0usize;
    for row in items.chunks(cols) {
        ui.row().w_fill().gap(4).children(|ui| {
            for item in row {
                let i = index;
                index += 1;
                ui.key(("remote-sticker", is_online_search, i), |ui| {
                    let hit = if let Some(bitmap) = &item.thumb {
                        image_tile(ui, bitmap, side, &format!("表情 #{}", i + 1))
                    } else {
                        remote_placeholder_tile(ui, item, side, i)
                    };
                    if hit.clicked() {
                        if let Some(bytes) = &item.bytes {
                            *attach_bytes = Some(bytes.clone());
                        } else if !item.loading {
                            *download_url = Some(item.url.clone());
                        }
                    }
                    ui.context_menu(&hit).children(|ui| {
                        if let Some(bytes) = &item.bytes {
                            if ui.menu_item("发送到草稿").icon(IconName::Send).clicked() {
                                *attach_bytes = Some(bytes.clone());
                            }
                            if ui
                                .menu_item("保存到本地贴图")
                                .icon(IconName::Download)
                                .clicked()
                            {
                                *save_bytes = Some((format!("remote-{i}.png"), bytes.clone()));
                            }
                        } else if ui
                            .menu_item("载入表情")
                            .icon(IconName::Download)
                            .disabled(item.loading)
                            .clicked()
                        {
                            *download_url = Some(item.url.clone());
                        }
                    });
                });
            }
        });
    }
}
