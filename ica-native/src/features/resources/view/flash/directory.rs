//! 闪传目录的明细、虚拟网格、查看菜单与局部缩放。

use super::file_meta;
use crate::features::resources::Action;
use crate::features::resources::browse::{Browser, FlashEntry, Query};
use cpui::{Align, Bitmap, CursorIcon, IconName, Ui};

const GAP: f32 = 8.0;

#[derive(Clone, Copy, Default, Hash, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Details,
    Small,
    Medium,
    Large,
}

#[derive(Clone, Copy, Default)]
pub struct Anchor {
    top: Option<(Mode, usize, usize, f32)>,
    pub restore: bool,
}

impl Mode {
    fn tile(self, ui: &Ui<'_>, zoom: f32) -> f32 {
        let base = match self {
            Self::Details => 48.0,
            Self::Small => 64.0,
            Self::Medium => 108.0,
            Self::Large => 168.0,
        };
        // Ctrl++/− 改应用字号，CPUI 的窗口缩放另在布局外处理；不要把它再乘一次。
        base * ui.theme().text_scale * zoom
    }
}

pub fn view_menu(ui: &mut Ui<'_>, mode: &mut Mode) {
    let trigger = ui
        .button("查看")
        .icon_end(IconName::ChevronDown)
        .outline()
        .small()
        .response();
    ui.dropdown_menu(&trigger).align(Align::End).children(|ui| {
        for (choice, label) in [
            (Mode::Details, "详细信息"),
            (Mode::Small, "小图"),
            (Mode::Medium, "中图"),
            (Mode::Large, "大图"),
        ] {
            if ui
                .menu_item(label)
                .when(*mode == choice, |item| {
                    item.icon(IconName::Check).aria_description("当前视图")
                })
                .clicked()
            {
                *mode = choice;
            }
        }
    });
}

pub fn entries(
    ui: &mut Ui<'_>,
    browse: &mut Browser,
    mode: Mode,
    zoom: f32,
    ready: bool,
    anchor: &mut Anchor,
    actions: &mut Vec<Action>,
) -> (Option<usize>, Option<f32>) {
    let Some(id) = browse.fileset.as_deref() else {
        return (None, None);
    };
    let details = mode == Mode::Details;
    let available = (ui.available_width() - 16.0).max(1.0);
    let tile_side = mode.tile(ui, zoom).min((available - 12.0).max(1.0));
    let card_width = (tile_side + 12.0).max(84.0).min(available);
    let columns = if details {
        1
    } else {
        (((available + GAP) / (card_width + GAP)) as usize).max(1)
    };
    let estimate = if details {
        tile_side.max(46.0) + 18.0
    } else {
        tile_side + 76.0
    };
    let files = &browse.files;
    let folders = &browse.folders;
    let owner = browse.owner().map(|owner| (owner.account, owner.uin));
    let thumbs = &mut browse.flash_thumbnails;
    let mut opened = None;
    let response = ui.key(
        ("flash-directory", owner, id, folders, mode, columns),
        |ui| {
            ui.list(files.len().div_ceil(columns))
                .estimated_row_height(estimate)
                .fill()
                .row_key(|row| (&files[row * columns].cli_fileid, row))
                .show(|ui, row| {
                    if details {
                        let file = &files[row];
                        let bitmap = thumbs.visible(ui, row, file, ready);
                        let item = Entry {
                            file,
                            bitmap: bitmap.as_ref(),
                            tile_side,
                            id,
                            folders,
                            ready,
                        };
                        if item.details(ui, actions) {
                            opened = Some(row);
                        }
                    } else {
                        ui.row().w_fill().gap(GAP).pb(GAP).children(|ui| {
                            for (i, file) in
                                files.iter().enumerate().skip(row * columns).take(columns)
                            {
                                let bitmap = thumbs.visible(ui, i, file, ready);
                                let item = Entry {
                                    file,
                                    bitmap: bitmap.as_ref(),
                                    tile_side,
                                    id,
                                    folders,
                                    ready,
                                };
                                ui.key(i, |ui| {
                                    if item.card(ui, card_width, actions) {
                                        opened = Some(i);
                                    }
                                });
                            }
                        });
                    }
                })
        },
    );
    // 视图变列或看图返回时仍锚定原来的首项。
    let (top, offset) = ui.top_row(&response);
    let restore = std::mem::take(&mut anchor.restore);
    if let Some((before_mode, before_columns, file, clip)) = anchor.top
        && (restore || (before_mode, before_columns) != (mode, columns))
    {
        ui.set_top_row(&response, file / columns, clip);
        anchor.top = Some((mode, columns, file, clip));
    } else {
        anchor.top = Some((mode, columns, top * columns, offset));
    }
    (opened, ui.pinch_on(&response).map(|pinch| pinch.factor))
}

struct Entry<'a> {
    file: &'a FlashEntry,
    bitmap: Option<&'a Bitmap>,
    tile_side: f32,
    id: &'a str,
    folders: &'a [(String, String)],
    ready: bool,
}

impl Entry<'_> {
    fn details(&self, ui: &mut Ui<'_>, actions: &mut Vec<Action>) -> bool {
        let theme = ui.theme();
        ui.column().w_fill().pb(4).children(|ui| {
            ui.row()
                .w_fill()
                .p(7)
                .gap(10)
                .items_center()
                .rounded_md()
                .bg(theme.surface)
                .children(|ui| {
                    let tile = self.tile(ui);
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.text(&self.file.name).font_medium().truncate();
                        ui.text(file_meta(self.file)).text_sm().muted().truncate();
                    });
                    let preview = self.preview_button(ui);
                    self.action(ui, false, actions);
                    tile || preview
                })
        })
    }

    fn card(&self, ui: &mut Ui<'_>, width: f32, actions: &mut Vec<Action>) -> bool {
        let theme = ui.theme();
        ui.column()
            .w(width)
            .p(6)
            .gap(4)
            .items_center()
            .rounded_md()
            .bg(theme.surface)
            .children(|ui| {
                let tile = self.tile(ui);
                ui.text(&self.file.name)
                    .text_sm()
                    .font_medium()
                    .w_fill()
                    .text_align(Align::Center)
                    .truncate()
                    .tooltip(&self.file.name);
                let preview = ui.row().gap(2).items_center().children(|ui| {
                    let preview = self.preview_button(ui);
                    self.action(ui, true, actions);
                    preview
                });
                tile || preview
            })
    }

    fn preview_button(&self, ui: &mut Ui<'_>) -> bool {
        self.file.is_image()
            && ui
                .button(format!("预览 {}", self.file.name))
                .icon(IconName::Eye)
                .icon_only()
                .tooltip("预览缩略图")
                .ghost()
                .small()
                .clicked()
    }

    fn action(&self, ui: &mut Ui<'_>, icon_only: bool, actions: &mut Vec<Action>) {
        if self.file.is_dir {
            // Bridge 偶尔把父目录也列出来，防止循环进入。
            let valid = !self.file.cli_fileid.is_empty()
                && !self
                    .folders
                    .iter()
                    .any(|(id, _)| id == &self.file.cli_fileid);
            if ui
                .button("打开")
                .icon(IconName::ChevronRight)
                .when(icon_only, |b| b.icon_only().tooltip("打开文件夹"))
                .ghost()
                .small()
                .disabled(!self.ready || !valid)
                .clicked()
            {
                let mut folders = self.folders.to_vec();
                folders.push((self.file.cli_fileid.clone(), self.file.name.clone()));
                actions.push(Action::Query(Query::Directory {
                    id: self.id.to_owned(),
                    folders,
                }));
            }
        } else if ui
            .button("下载")
            .when(icon_only, |b| {
                b.icon(IconName::Download).icon_only().tooltip("下载文件")
            })
            .outline()
            .small()
            .disabled(!self.ready)
            .clicked()
        {
            actions.push(Action::Flash {
                files: vec![self.file.wire_value()],
                prefix: String::new(),
            });
        }
    }

    fn tile(&self, ui: &mut Ui<'_>) -> bool {
        let theme = ui.theme();
        let tile = ui
            .stack()
            .size(self.tile_side, self.tile_side)
            .center()
            .rounded_md()
            .bg(theme.muted);
        let draw = |ui: &mut Ui<'_>| {
            if let Some(bitmap) = self.bitmap {
                let (w, h) = bitmap.size();
                let factor = self.tile_side / w.max(h) as f32;
                ui.image(bitmap)
                    .size(w as f32 * factor, h as f32 * factor)
                    .alt(format!("{}的缩略图", self.file.name));
            } else {
                let icon = if self.file.is_dir {
                    IconName::Folder
                } else if self.file.is_image() {
                    IconName::Image
                } else {
                    IconName::File
                };
                ui.icon(icon)
                    .size((self.tile_side * 0.45).min(52.0))
                    .text_color(if self.file.is_dir {
                        theme.accent
                    } else {
                        theme.muted_foreground
                    });
            }
        };
        if self.file.is_image() {
            let ((), response) = tile
                .hover(|style| style.border(1, theme.accent))
                .children_with_response(draw);
            if response.hovered() {
                ui.set_cursor(CursorIcon::Pointer);
            }
            response.clicked()
        } else {
            tile.children(draw);
            false
        }
    }
}
