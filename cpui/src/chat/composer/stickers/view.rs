//! 本地贴图与漫游、在线表情两个面板：点击只往草稿追加附件或排队命令。

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use cpui::{FileDialog, FileDialogOutcome, IconName, Ui};
use serde_json::json;

use crate::chat::composer::stickers::{EXTENSIONS, StickerHub, stickers_dir};
use crate::chat::composer::{Draft, toolbar};
use crate::ica::IcaCommand;

pub fn show_local_stickers(
    ui: &mut Ui<'_>,
    hub: &mut StickerHub,
    draft: &mut Draft,
    online_uid: Option<i64>,
    account: usize,
    pending_cmd: &mut Option<(Option<i64>, IcaCommand)>,
) -> bool {
    hub.ensure_loaded();
    hub.poll();

    if hub.importing {
        match ui.file_dialog_outcome("sticker-import-files") {
            Some(FileDialogOutcome::Chosen(paths)) => {
                hub.importing = false;
                match hub.import_files(paths) {
                    Ok(n) => hub.notice = Some(format!("已导入 {n} 张本地贴图")),
                    Err(e) => hub.notice = Some(e.to_owned()),
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                hub.importing = false;
            }
            Some(_) | None => {}
        }
    }

    let mut attached = false;
    let mut delete_rel: Option<String> = None;
    let mut create_cat = false;

    ui.row().w_fill().gap(4).items_center().children(|ui| {
        if ui.button("导入贴图").outline().small().clicked() {
            hub.importing = true;
            ui.show_file_dialog(
                "sticker-import-files",
                FileDialog::open_files()
                    .title("选择贴图图片")
                    .filter("图片", EXTENSIONS),
            );
        }
        if hub.sync_supported
            && online_uid.is_some()
            && ui
                .button(if hub.sync_busy {
                    "同步中…"
                } else {
                    "同步 Bridge"
                })
                .outline()
                .small()
                .disabled(hub.sync_busy)
                .clicked()
        {
            hub.sync_busy = true;
            hub.sync_account = Some(account);
            *pending_cmd = Some((
                online_uid,
                IcaCommand::SocketApiCall {
                    event: "stickerSync:requestToken".into(),
                    args: vec![],
                    expect_ack: true,
                },
            ));
        }
        if ui.button("刷新").ghost().small().clicked() {
            hub.reload();
        }
    });

    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let inp = ui
            .text_input(&mut hub.new_category)
            .placeholder("新建分类名称")
            .aria_label("新建贴图分类")
            .w_fill()
            .response();
        if (inp.submitted() || ui.button("新建分类").ghost().small().clicked())
            && !hub.new_category.trim().is_empty()
        {
            create_cat = true;
        }
    });
    if create_cat {
        let name = hub.new_category.clone();
        match hub.create_category(&name) {
            Ok(()) => {
                hub.new_category.clear();
                hub.notice = Some(format!("已创建分类：{name}"));
            }
            Err(e) => hub.notice = Some(e.to_owned()),
        }
    }

    ui.flow().w_fill().gap(4).children(|ui| {
        if ui
            .button("默认")
            .small()
            .when(hub.selected_category.is_empty(), |b| b.primary())
            .clicked()
        {
            hub.selected_category.clear();
        }
        for cat in &hub.categories {
            let active = hub.selected_category == *cat;
            if ui
                .button(cat)
                .small()
                .when(active, |b| b.primary())
                .clicked()
            {
                hub.selected_category = cat.clone();
            }
        }
    });

    if let Some(notice) = &hub.notice {
        ui.text(notice).text_sm().muted();
    }

    let sel_cat = hub.selected_category.clone();
    let sort = hub.sticker_sort;
    let visible = hub.picker_items(sort);

    if visible.is_empty() {
        ui.text("当前分类暂无本地贴图，可点击「导入贴图」。")
            .text_sm()
            .muted();
        return false;
    }

    let mut picked: Option<PathBuf> = None;
    let mut move_target: Option<(String, String)> = None;
    let cats = hub.categories.clone();
    ui.scroll().w_fill().h(170).children(|ui| {
        ui.flow().gap(6).children(|ui| {
            for (idx, item) in visible.iter().enumerate() {
                ui.key(("local-sticker", idx, &item.rel_path), |ui| {
                    ui.row()
                        .bg_muted()
                        .rounded_md()
                        .items_center()
                        .gap(2)
                        .children(|ui| {
                            let clicked = if let Some(bitmap) = &item.thumb {
                                let (w, h) = bitmap.size();
                                let scale = 32.0 / w.max(h).max(1) as f32;
                                ui.stack().size(38, 38).center().children(|ui| {
                                    ui.image(bitmap).size(w as f32 * scale, h as f32 * scale);
                                    ui.button("")
                                        .w(38)
                                        .large()
                                        .link()
                                        .aria_label(&item.name)
                                        .tooltip(&item.name)
                                        .clicked()
                                })
                            } else {
                                ui.button(&item.name).small().ghost().clicked()
                            };
                            if clicked {
                                picked = Some(item.full_path.clone());
                            }
                            if !cats.is_empty()
                                && let Some(first_other) = cats.iter().find(|c| **c != sel_cat)
                                && ui
                                    .button("移")
                                    .ghost()
                                    .small()
                                    .tooltip(format!("移动到 {first_other}"))
                                    .clicked()
                            {
                                move_target = Some((item.rel_path.clone(), first_other.clone()));
                            }
                            if toolbar::icon(ui, IconName::Close, "删除贴图").clicked() {
                                delete_rel = Some(item.rel_path.clone());
                            }
                        });
                });
            }
        });
    });

    if let Some(path) = picked
        && let Ok(bytes) = fs::read(path)
    {
        // 贴图库的图按表情通道发送。
        let res = draft
            .attachments
            .append_stickers(std::iter::once(Arc::from(bytes)));
        attached = res.is_ok();
        draft.attached(ui, res);
    }
    if let Some((rel, target)) = move_target {
        let _ = hub.move_local(&rel, &target);
    }
    if let Some(rel) = delete_rel {
        let _ = hub.delete_local(&rel);
    }
    attached
}

pub fn show_roaming_or_online(
    ui: &mut Ui<'_>,
    hub: &mut StickerHub,
    draft: &mut Draft,
    online_uid: Option<i64>,
    is_online_search: bool,
    pending_cmd: &mut Option<(Option<i64>, IcaCommand)>,
) -> bool {
    hub.poll();
    let mut attached = false;
    let mut download_url: Option<String> = None;
    let mut attach_bytes: Option<Arc<[u8]>> = None;
    let mut save_bytes: Option<(String, Arc<[u8]>)> = None;

    if is_online_search {
        let mut search_now = false;
        let mut load_more = false;
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            let inp = ui
                .text_input(&mut hub.online_query)
                .placeholder("输入关键词搜索在线表情")
                .aria_label("搜索在线表情")
                .w_fill()
                .response();
            if (inp.submitted() || ui.button("搜索").primary().small().clicked())
                && !hub.online_query.trim().is_empty()
            {
                search_now = true;
            }
        });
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
                hub.notice = Some("需要连接 Bridge 才能搜索在线表情".into());
            }
        }
        if !hub.online_next_cursor.is_empty()
            && !hub.online_loading
            && ui.button("加载更多结果").outline().small().clicked()
        {
            load_more = true;
        }
        if load_more && let Some(uid) = online_uid {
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
    } else if ui
        .button(if hub.roaming_loading {
            "拉取中…"
        } else {
            "拉取漫游表情"
        })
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

    if let Some(notice) = &hub.notice {
        ui.text(notice).text_sm().muted();
    }

    let items = if is_online_search {
        &hub.online_results
    } else {
        &hub.roaming
    };
    if items.is_empty() {
        ui.text("暂无结果").text_sm().muted();
        return false;
    }
    ui.scroll().w_fill().h(170).children(|ui| {
        ui.flow().gap(6).children(|ui| {
            for (i, item) in items.iter().enumerate() {
                ui.key(("remote-sticker", is_online_search, i), |ui| {
                    ui.row()
                        .bg_muted()
                        .rounded_md()
                        .p(4)
                        .gap(4)
                        .items_center()
                        .children(|ui| {
                            if let Some(bitmap) = &item.thumb {
                                let (w, h) = bitmap.size();
                                let scale = 32.0 / w.max(h).max(1) as f32;
                                ui.image(bitmap).size(w as f32 * scale, h as f32 * scale);
                            }
                            if let Some(bytes) = &item.bytes {
                                if ui.button("发送").small().primary().clicked() {
                                    attach_bytes = Some(bytes.clone());
                                }
                                if ui.button("存本地").small().ghost().clicked() {
                                    save_bytes = Some((format!("remote-{i}.png"), bytes.clone()));
                                }
                            } else if ui
                                .button(if item.loading {
                                    "加载…".to_owned()
                                } else {
                                    format!("载入 #{}", i + 1)
                                })
                                .small()
                                .outline()
                                .disabled(item.loading)
                                .clicked()
                            {
                                download_url = Some(item.url.clone());
                            }
                        });
                });
            }
        });
    });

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
                hub.notice = Some("已导入本地贴图".into());
            }
        }
    }
    attached
}
