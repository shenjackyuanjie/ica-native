//! QQ 闪传：分享输入、目录导航、缩略图、下载和新建入口。

mod directory;
mod preview;

#[cfg(test)]
#[path = "../tests/flash_view.rs"]
mod tests;

use crate::features::resources::browse::{Browser, FlashEntry, Owner, Query};
use crate::features::resources::{Action, Resources, owner_label};
use cpui::{Align, IconName, Ui};
use directory::{Anchor, Mode};
use preview::Gallery;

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
    let busy = resources.browse.pending();
    let choosing = resources.pending_flash.is_some();
    let connected = online && owner.is_some();
    let ready = connected && !busy && !choosing;
    let create_label = resources.flash_create.entry_label();
    let browse = &mut resources.browse;
    let mut mode = ui.local("flash-view-mode", Mode::default);
    let mut zoom = ui.local("flash-thumbnail-zoom", || 1.0_f32);
    let owner_key = owner.map(|owner| (owner.account, owner.uin));
    browse.flash_thumbnails.poll();
    let anchor_key = ("flash-anchor", owner_key, &browse.fileset, &browse.folders);
    let mut anchor = ui.local(anchor_key, Anchor::default);
    let preview_key = ("flash-preview", owner_key, &browse.fileset, &browse.folders);
    if let Some(mut gallery) = ui.local(preview_key, || None::<Gallery>)
        && !busy
    {
        let open = preview::show(
            ui,
            &browse.files,
            &mut browse.flash_thumbnails,
            &mut gallery,
            connected,
        );
        if !open {
            browse.flash_thumbnails.close_preview();
            ui.request_repaint();
        }
        ui.local_mut(
            preview_key,
            || None::<Gallery>,
            |slot| *slot = open.then_some(gallery),
        );
        return;
    }
    browse.flash_thumbnails.close_preview();
    // 两个账号的输入都为空时，CPUI 不会自动清除上一账号的撤销历史。
    ui.key(("flash-input", browse.input_scope()), |ui| {
        open_row(ui, browse, ready, actions);
    });
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if let Some(label) = owner_label(owner, accounts) {
            ui.text(format!("查询账号：{label}"))
                .text_sm()
                .muted()
                .truncate();
        }
        ui.spacer();
        if ui.button(create_label).outline().small().clicked() {
            actions.push(Action::FlashCreate(
                crate::features::resources::flash_create::Action::Show(true),
            ));
        }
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
        ui.text(error)
            .text_sm()
            .text_color(danger)
            .truncate()
            .tooltip(error);
    }
    if let Some(note) = &browse.note {
        ui.text(note).text_sm().muted().truncate().tooltip(note);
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
    directory_header(ui, browse, &id, ready, &mut mode, actions);
    ui.local_mut("flash-view-mode", Mode::default, |stored| *stored = mode);
    let mut gallery = None;
    if browse.files.is_empty() {
        if busy {
            empty(ui, "正在读取目录…", "");
        } else {
            empty(ui, "当前目录为空", "此目录没有可显示的文件或文件夹。");
        }
    } else {
        let (opened, factor) =
            directory::entries(ui, browse, mode, zoom, ready, &mut anchor, actions);
        gallery = opened.and_then(|index| Gallery::from_row(&browse.files, index));
        if gallery.is_some() {
            anchor.restore = true;
            ui.request_repaint();
        }
        if let Some(factor) = factor {
            let resized = (zoom * factor).clamp(0.5, 2.0);
            if resized.to_bits() != zoom.to_bits() {
                zoom = resized;
                ui.request_repaint();
            }
        }
    }
    ui.local_mut("flash-thumbnail-zoom", || 1.0, |stored| *stored = zoom);
    let anchor_key = ("flash-anchor", owner_key, &browse.fileset, &browse.folders);
    ui.local_mut(anchor_key, Anchor::default, |stored| *stored = anchor);
    let preview_key = ("flash-preview", owner_key, &browse.fileset, &browse.folders);
    ui.local_mut(preview_key, || None::<Gallery>, |slot| *slot = gallery);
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
    mode: &mut Mode,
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
                directory::view_menu(ui, mode);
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
