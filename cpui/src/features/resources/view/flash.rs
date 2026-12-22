//! QQ 闪传：分享输入、目录导航、缩略图和显式下载。

use crate::features::resources::browse::{Browser, FlashEntry, Owner, Query};
use crate::features::resources::{Action, Resources, owner_label};
use cpui::{Align, Bitmap, IconName, Ui};

/// 闪传分享链接、分享码或文件集 ID 的输入上限。
const MAX_INPUT: usize = 2048;
const TILE: f32 = 48.0;

pub fn show(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    owner: Option<Owner>,
    accounts: &[(usize, String)],
    online: bool,
    actions: &mut Vec<Action>,
) {
    let busy = resources.browse.pending();
    let choosing = resources.pending_flash.is_some();
    let connected = online && owner.is_some();
    let ready = connected && !busy && !choosing;
    let browse = &mut resources.browse;
    open_row(ui, browse, ready, actions);
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if let Some(label) = owner_label(owner, accounts) {
            ui.text(format!("查询账号：{label}"))
                .text_sm()
                .muted()
                .truncate();
        }
        ui.spacer();
        let status = if choosing {
            "等待选择保存目录…"
        } else if busy {
            "查询中…"
        } else if !connected {
            "当前账号不可用"
        } else {
            ""
        };
        if !status.is_empty() {
            ui.text(status).text_sm().muted();
        }
    });
    if let Some(error) = &browse.error {
        let danger = ui.theme().danger;
        ui.text(error).text_sm().text_color(danger);
    }
    if let Some(note) = &browse.note {
        ui.text(note).text_sm().muted();
    }
    let Some(id) = browse.fileset.clone() else {
        if busy {
            empty(ui, "正在打开闪传…", "正在向当前账号查询文件集。");
        } else {
            empty(
                ui,
                "打开闪传分享",
                "输入分享链接、分享码或文件集 ID，即可浏览目录。",
            );
        }
        return;
    };
    directory_header(ui, browse, &id, ready, actions);
    if browse.files.is_empty() {
        if busy {
            empty(ui, "正在读取目录…", "");
        } else {
            empty(ui, "当前目录为空", "此目录没有可显示的文件或文件夹。");
        }
    } else {
        entries(ui, browse, &id, ready, actions);
    }
}

fn open_row(ui: &mut Ui<'_>, browse: &mut Browser, ready: bool, actions: &mut Vec<Action>) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let submitted = ui
            .text_input(&mut browse.input)
            .placeholder("分享链接、分享码或文件集 ID")
            .aria_label("闪传分享链接或文件集 ID")
            .max_length(MAX_INPUT)
            .w_fill()
            .response()
            .submitted();
        let input = browse.input.trim();
        let clicked = ui
            .button("打开闪传")
            .primary()
            .disabled(!ready || input.is_empty())
            .clicked();
        if ready && !input.is_empty() && (clicked || submitted) {
            actions.push(Action::Query(Query::Resolve(input.to_owned())));
        }
    });
}

fn directory_header(
    ui: &mut Ui<'_>,
    browse: &Browser,
    id: &str,
    ready: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    ui.column()
        .w_fill()
        .p(10)
        .gap(8)
        .rounded_md()
        .bg(theme.muted)
        .children(|ui| {
            let depth = browse.folders.len();
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.icon(IconName::FolderOpen)
                    .size(17)
                    .text_color(theme.accent);
                let folder_path = match browse.folders.as_slice() {
                    [] => "根目录".to_owned(),
                    [(_, name)] => format!("根目录 › {name}"),
                    [(_, parent), (_, name)] => format!("根目录 › {parent} › {name}"),
                    [.., (_, parent), (_, name)] => format!("根目录 › … › {parent} › {name}"),
                };
                ui.text(folder_path).font_semibold().truncate();
                ui.spacer();
                ui.text(format!("{} 项", browse.files.len()))
                    .text_sm()
                    .muted();
            });
            ui.row().w_fill().gap(4).items_center().children(|ui| {
                if depth > 0 {
                    if ui
                        .button("上一级")
                        .ghost()
                        .small()
                        .disabled(!ready)
                        .clicked()
                    {
                        let folders = browse.folders[..depth - 1].to_vec();
                        actions.push(Action::Query(Query::Directory {
                            id: id.to_owned(),
                            folders,
                        }));
                    }
                    if depth > 1
                        && ui
                            .button("根目录")
                            .ghost()
                            .small()
                            .disabled(!ready)
                            .clicked()
                    {
                        actions.push(Action::Query(Query::Directory {
                            id: id.to_owned(),
                            folders: Vec::new(),
                        }));
                    }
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
                        folders: browse.folders.clone(),
                    }));
                }
                ui.spacer();
                if ui
                    .button("下载当前目录")
                    .icon(IconName::Download)
                    .primary()
                    .small()
                    .disabled(!ready || browse.files.is_empty())
                    .clicked()
                {
                    // 目录项由 Bridge 递归展开；把当前层条目按原协议回传。
                    actions.push(Action::Flash {
                        files: browse.files.iter().map(FlashEntry::wire_value).collect(),
                        prefix: String::new(),
                    });
                }
            });
        });
}

fn entries(
    ui: &mut Ui<'_>,
    browse: &mut Browser,
    id: &str,
    ready: bool,
    actions: &mut Vec<Action>,
) {
    let files = &browse.files;
    let folders = &browse.folders;
    let thumbnails = &mut browse.flash_thumbnails;
    thumbnails.poll();
    let parent = folders.last().map_or("", |(key, _)| key.as_str());
    ui.key(("flash-directory", id, parent), |ui| {
        ui.list(files.len())
            .estimated_row_height(66)
            .fill()
            .row_key(|i| (&files[i].cli_fileid, i))
            .show(|ui, i| {
                let file = &files[i];
                let bitmap = thumbnails.visible(ui, i, file, ready);
                let theme = ui.theme();
                ui.column().w_fill().pb(4).children(|ui| {
                    ui.row()
                        .w_fill()
                        .h(62)
                        .px(8)
                        .gap(10)
                        .items_center()
                        .rounded_md()
                        .bg(theme.surface)
                        .children(|ui| {
                            tile(ui, file, bitmap.as_ref());
                            ui.column().w_fill().gap(2).children(|ui| {
                                ui.text(&file.name).font_medium().truncate();
                                ui.text(file_meta(file)).text_sm().muted().truncate();
                            });
                            if file.is_dir {
                                // Bridge 偶尔把父目录也列出来，防止循环进入。
                                let valid = !file.cli_fileid.is_empty()
                                    && !folders.iter().any(|(id, _)| id == &file.cli_fileid);
                                if ui
                                    .button("打开")
                                    .icon(IconName::ChevronRight)
                                    .ghost()
                                    .small()
                                    .disabled(!ready || !valid)
                                    .clicked()
                                {
                                    let mut path = folders.clone();
                                    path.push((file.cli_fileid.clone(), file.name.clone()));
                                    actions.push(Action::Query(Query::Directory {
                                        id: id.to_owned(),
                                        folders: path,
                                    }));
                                }
                            } else if ui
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
                });
            });
    });
}

fn tile(ui: &mut Ui<'_>, file: &FlashEntry, bitmap: Option<&Bitmap>) {
    let theme = ui.theme();
    ui.stack()
        .size(TILE, TILE)
        .center()
        .rounded_md()
        .bg(theme.muted)
        .children(|ui| {
            if let Some(bitmap) = bitmap {
                let (w, h) = bitmap.size();
                let scale = TILE / w.max(h) as f32;
                ui.image(bitmap)
                    .size((w as f32 * scale).max(1.0), (h as f32 * scale).max(1.0))
                    .alt(format!("{}的缩略图", file.name));
            } else {
                let icon = if file.is_dir {
                    IconName::Folder
                } else if file.is_image() {
                    IconName::Image
                } else {
                    IconName::File
                };
                ui.icon(icon).size(22).text_color(if file.is_dir {
                    theme.accent
                } else {
                    theme.muted_foreground
                });
            }
        });
}

fn file_meta(file: &FlashEntry) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    const GIB: u64 = MIB * 1024;

    if file.is_dir {
        return "文件夹".to_owned();
    }
    let kind = if file.is_image() { "图片" } else { "文件" };
    let Some(bytes) = file.bytes() else {
        return kind.to_owned();
    };
    let size = match bytes {
        0..KIB => format!("{bytes} 字节"),
        KIB..MIB => format!("{:.1} KiB", bytes as f64 / KIB as f64),
        MIB..GIB => format!("{:.1} MiB", bytes as f64 / MIB as f64),
        _ => format!("{:.1} GiB", bytes as f64 / GIB as f64),
    };
    format!("{kind} · {size}")
}

fn empty(ui: &mut Ui<'_>, title: &str, hint: &str) {
    let theme = ui.theme();
    ui.column().fill().center().p(16).gap(8).children(|ui| {
        ui.icon(IconName::FolderOpen)
            .size(30)
            .text_color(theme.muted_foreground);
        ui.text(title)
            .font_semibold()
            .text_align(Align::Center)
            .w_fill();
        if !hint.is_empty() {
            ui.text(hint)
                .text_sm()
                .muted()
                .text_align(Align::Center)
                .w_fill();
        }
    });
}
