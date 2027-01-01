//! 仿 Electron 侧边栏的表情与贴图面板。只缓存当前用过的首帧缩略图，不把收藏写入真实配置。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use cpui::{Align, Bitmap, Color, CursorIcon, IconName, Response, Side, Ui, Window};

use crate::chat::composer::{Draft, attachment::Pending, stickers, stickers::StickerHub};
use crate::chat::superface;
use crate::preferences::StickerPanelLayout;
use crate::{
    chat::face_data, ica::IcaCommand, model::Chat, model::MAX_IMAGE_BYTES, model::MAX_TOTAL_BYTES,
};

pub const SIDEBAR_DEFAULT: f32 = 320.0;
pub const SIDEBAR_MIN: f32 = 300.0;
pub const SIDEBAR_MAX: f32 = 500.0;
pub const BOTTOM_DEFAULT: f32 = 280.0;
pub const BOTTOM_MIN: f32 = 200.0;
pub const BOTTOM_MAX: f32 = 500.0;
const RECENT_FACE_LIMIT: usize = 18;
const SIDE_SPLIT_MIN_WIDTH: f32 = 640.0;
const BOTTOM_SPLIT_MIN_HEIGHT: f32 = 460.0;

const COMMON_EMOJIS: &[&str] = &[
    "😀", "😃", "😄", "😁", "😆", "😅", "🤣", "😂", "🙂", "😉", "😊", "😇", "🥰", "😍", "🤩", "😘",
    "😋", "😛", "😜", "🤪", "🤔", "🤫", "🤭", "🤨", "😐", "😑", "😶", "😏", "😒", "🙄", "😬", "😌",
    "😔", "😪", "🤤", "😴", "😷", "🤒", "🥵", "🥶", "😵", "🤯", "😎", "🥳", "🥺", "😭", "😤", "😠",
    "😡", "🤬", "😱", "😳", "👍", "👎", "👌", "✌️", "🤞", "🙏", "👏", "🤝", "💪", "❤️", "🧡", "💛",
    "💚", "💙", "💜", "💔", "✨", "🎉", "🔥", "⭐", "🌙", "🌸", "☕", "🍺", "🎂", "🐱", "🐶", "🐼",
    "🐸",
];

/// 按表情编号懒加载的缓存表：每个编号第一次用到时才读取或解码，之后常驻。
type Cache<T> = HashMap<u16, OnceLock<Option<T>>>;

pub fn name(id: u16) -> Option<&'static str> {
    face_data::get_face_name(id)
}

/// 内置 `assets/face/NNN.apng` 的原始字节：按编号懒读、只保留看过的那几张。
/// 资源是动画 PNG 或静态 PNG；超过单张图片上限的异常文件不加载。
pub fn asset(id: u16) -> Option<Arc<[u8]>> {
    static CACHE: OnceLock<Cache<Arc<[u8]>>> = OnceLock::new();
    if !face_data::has_face(id) {
        return None;
    }
    let cache = CACHE.get_or_init(|| {
        face_data::all_face_ids()
            .map(|id| (id, OnceLock::new()))
            .collect()
    });
    cache
        .get(&id)?
        .get_or_init(|| {
            let path = face_data::face_path(id)?;
            let bytes = std::fs::read(path).ok()?;
            (bytes.len() <= MAX_IMAGE_BYTES).then(|| Arc::from(bytes))
        })
        .clone()
}

pub fn bitmap(id: u16) -> Option<Bitmap> {
    // 按需读入内置 APNG，最多保留一套 36px 静态缩略图。
    static CACHE: OnceLock<Cache<Bitmap>> = OnceLock::new();
    if !face_data::has_face(id) {
        return None;
    }
    let cache = CACHE.get_or_init(|| {
        face_data::all_face_ids()
            .map(|id| (id, OnceLock::new()))
            .collect()
    });
    cache
        .get(&id)?
        .get_or_init(|| {
            let bytes = asset(id)?;
            let thumb = crate::media::viewer::decode(&bytes)?
                .thumbnail(36, 36)
                .into_rgba8();
            Bitmap::from_rgba(thumb.width(), thumb.height(), thumb.into_raw())
        })
        .clone()
}

/// 表情资源首帧的原始尺寸位图：超级表情动图未就绪或本身不可动时用它兜底大图。
pub fn still(id: u16) -> Option<Bitmap> {
    static CACHE: OnceLock<Cache<Bitmap>> = OnceLock::new();
    if !face_data::has_face(id) {
        return None;
    }
    let cache = CACHE.get_or_init(|| {
        face_data::all_face_ids()
            .map(|id| (id, OnceLock::new()))
            .collect()
    });
    cache
        .get(&id)?
        .get_or_init(|| {
            let bytes = asset(id)?;
            let image = crate::media::viewer::decode(&bytes)?.into_rgba8();
            Bitmap::from_rgba(image.width(), image.height(), image.into_raw())
        })
        .clone()
}

#[derive(Default)]
pub struct Favorites {
    sessions: HashMap<usize, Vec<Pending>>,
    pub stickers: StickerHub,
    /// 表情面板是否提供「超级表情」入口；由偏好每帧写入，关闭后历史与入口一起停用。
    pub super_face: bool,
    /// 表情面板布局；由偏好每帧写入，决定右侧边栏还是停靠窗口底部。
    pub sticker_panel: StickerPanelLayout,
    /// 漫游缩略图沿用已保存的自动加载图片偏好。
    auto_roaming: bool,
    /// 已打开表情侧边栏的窗口集合（主窗与各独立聊天窗彼此独立）。
    open_windows: HashSet<Window>,
    /// 用户拖动后的侧边栏宽度（逻辑像素）。
    pub sidebar_width: Option<f32>,
    /// 用户拖动后的底部停靠面板高度（逻辑像素）。
    pub bottom_height: Option<f32>,
    /// 最近使用过的 QQ 表情编号（最多 18 个，与原版一致）。
    pub recent_faces: Vec<u16>,
}

impl Favorites {
    pub fn remove_account(&mut self, account: usize) {
        self.sessions.remove(&account);
    }

    pub fn is_open(&self, window: Window) -> bool {
        self.open_windows.contains(&window)
    }

    pub fn close(&mut self, window: Window) -> bool {
        self.open_windows.remove(&window)
    }

    pub fn toggle_open(&mut self, window: Window) {
        if !self.open_windows.remove(&window) {
            self.open_windows.insert(window);
        }
    }

    pub fn push_recent_face(&mut self, id: u16) {
        self.recent_faces.retain(|&existing| existing != id);
        self.recent_faces.insert(0, id);
        self.recent_faces.truncate(RECENT_FACE_LIMIT);
    }

    pub fn add(&mut self, account: usize, bytes: Arc<[u8]>) -> Result<(), &'static str> {
        let items = self.sessions.entry(account).or_default();
        if items.iter().any(|item| item.bytes == bytes) {
            return Err("已收藏此表情");
        }
        if items.len() >= 48
            || items.iter().map(|item| item.bytes.len()).sum::<usize>() + bytes.len()
                > MAX_TOTAL_BYTES
        {
            return Err("本次会话收藏已满（48 张或 32 MiB）");
        }
        items.push(Pending::new(bytes)?);
        Ok(())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum StickerTab {
    Stickers,
    #[default]
    Faces,
    Roaming,
    Emoji,
    Favorites,
    Online,
}

#[derive(Clone, Default)]
struct Picker {
    tab: StickerTab,
    previous_tab: StickerTab,
    query: String,
    public_library: bool,
}

fn face_tile(ui: &mut Ui<'_>, bitmap: &Bitmap, side: f32, title: &str) -> Response {
    let t = ui.theme();
    let (w, h) = bitmap.size();
    let inner = (side - 6.0).max(16.0);
    let scale = inner / w.max(h).max(1) as f32;
    let clear = Color::hex(0).alpha(0.0);
    ui.stack()
        .size(side, side)
        .center()
        .rounded_md()
        .border(1, clear)
        .hover(|s| s.bg(t.muted).border(1, t.border_strong))
        .active(|s| s.bg(t.accent.alpha(0.14)))
        .children(|ui| {
            ui.image(bitmap)
                .size((w as f32 * scale).max(1.0), (h as f32 * scale).max(1.0))
                .alt(title);
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .aria_label(title)
                .tooltip(title)
                .response()
        })
}

#[derive(Clone, Copy)]
enum FaceClick {
    Normal { allow_super_menu: bool },
    Super,
}

fn face_grid(
    ui: &mut Ui<'_>,
    ids: &[u16],
    cols: usize,
    side: f32,
    mode: FaceClick,
    choice: &mut Option<String>,
    picked_lottie: &mut Option<(u16, String)>,
) {
    let as_super_default = matches!(mode, FaceClick::Super);
    let allow_super_menu = matches!(
        mode,
        FaceClick::Normal {
            allow_super_menu: true
        }
    );
    for row in ids.chunks(cols) {
        ui.row().w_fill().gap(2).children(|ui| {
            for &id in row {
                let face_name = name(id).unwrap_or("QQ 表情");
                let title = if as_super_default {
                    format!("{face_name} · 超级表情")
                } else {
                    format!("{face_name} · {id}")
                };
                ui.key(("face-tile", as_super_default, id), |ui| {
                    let hit = if let Some(bitmap) = bitmap(id) {
                        face_tile(ui, &bitmap, side, &title)
                    } else {
                        ui.button(id)
                            .w(side)
                            .ghost()
                            .aria_label(&title)
                            .tooltip(&title)
                            .response()
                    };
                    if hit.clicked() {
                        if as_super_default {
                            if let Some(content) = superface::content(id) {
                                *picked_lottie = Some((id, content));
                            }
                        } else {
                            *choice = Some(format!("[Face: {id}]"));
                        }
                    }
                    if allow_super_menu && let Some(content) = superface::content(id) {
                        ui.context_menu(&hit).children(|ui| {
                            if ui.menu_item("作为普通表情插入").clicked() {
                                *choice = Some(format!("[Face: {id}]"));
                            }
                            if ui
                                .menu_item("作为超级表情发送")
                                .icon(IconName::Sparkle)
                                .clicked()
                            {
                                *picked_lottie = Some((id, content));
                            }
                        });
                    }
                });
            }
        });
    }
}

fn qq_panel(
    ui: &mut Ui<'_>,
    picker: &mut Picker,
    recent_faces: &[u16],
    super_face: bool,
) -> (Option<String>, Option<(u16, String)>) {
    let t = ui.theme();
    ui.row().w_fill().px(8).py(6).children(|ui| {
        ui.text_input(&mut picker.query)
            .aria_label("搜索 QQ 表情")
            .placeholder("输入表情名或编号")
            .clearable()
            .w_fill();
    });
    ui.row().w_fill().h(1).bg(t.border);

    let query = picker.query.trim();
    let avail = ui.available_width();
    let inner = (avail - 16.0).max(160.0);
    let cols = ((inner + 2.0) / 38.0).floor().clamp(5.0, 12.0) as usize;
    let side = ((inner - 2.0 * cols.saturating_sub(1) as f32) / cols as f32).clamp(30.0, 44.0);

    let mut choice = None;
    let mut picked_lottie = None;

    if !query.is_empty() {
        let matches: Vec<u16> = face_data::all_face_ids()
            .filter(|id| name(*id).is_some_and(|n| n.contains(query)) || id.to_string() == query)
            .collect();
        if matches.is_empty() {
            ui.column().fill().center().p(16).children(|ui| {
                ui.text("未找到表情").text_sm().muted();
            });
            return (None, None);
        }
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().p(6).gap(2).children(|ui| {
                face_grid(
                    ui,
                    &matches,
                    cols,
                    side,
                    FaceClick::Normal {
                        allow_super_menu: super_face,
                    },
                    &mut choice,
                    &mut picked_lottie,
                );
            });
        });
        return (choice, picked_lottie);
    }

    let all_faces: Vec<u16> = face_data::all_face_ids().collect();
    let super_faces: Vec<u16> = if super_face {
        superface::faces().collect()
    } else {
        Vec::new()
    };

    ui.scroll().fill().children(|ui| {
        ui.column().w_fill().p(6).gap(6).children(|ui| {
            if !recent_faces.is_empty() {
                ui.text("最近使用").text_sm().muted().mx(2);
                ui.column().w_fill().gap(2).children(|ui| {
                    face_grid(
                        ui,
                        recent_faces,
                        cols,
                        side,
                        FaceClick::Normal {
                            allow_super_menu: super_face,
                        },
                        &mut choice,
                        &mut picked_lottie,
                    );
                });
            }
            if !super_faces.is_empty() {
                ui.row()
                    .w_fill()
                    .px(2)
                    .gap(6)
                    .items_center()
                    .children(|ui| {
                        ui.text("超级表情").text_sm().muted();
                        ui.text("点击发送超级表情").text_size(11).muted();
                    });
                ui.column().w_fill().gap(2).children(|ui| {
                    face_grid(
                        ui,
                        &super_faces,
                        cols,
                        side,
                        FaceClick::Super,
                        &mut choice,
                        &mut picked_lottie,
                    );
                });
            }
            ui.text("全部表情").text_sm().muted().mx(2);
            ui.column().w_fill().gap(2).children(|ui| {
                face_grid(
                    ui,
                    &all_faces,
                    cols,
                    side,
                    FaceClick::Normal {
                        allow_super_menu: super_face,
                    },
                    &mut choice,
                    &mut picked_lottie,
                );
            });
        });
    });

    (choice, picked_lottie)
}

fn emoji_panel(ui: &mut Ui<'_>) -> Option<String> {
    let t = ui.theme();
    let avail = ui.available_width();
    let inner = (avail - 16.0).max(160.0);
    let cols = ((inner + 2.0) / 38.0).floor().clamp(5.0, 14.0) as usize;
    let side = ((inner - 2.0 * cols.saturating_sub(1) as f32) / cols as f32).clamp(32.0, 44.0);
    let mut choice = None;
    ui.scroll().fill().children(|ui| {
        ui.column().w_fill().p(6).gap(2).children(|ui| {
            for row in COMMON_EMOJIS.chunks(cols) {
                ui.row().w_fill().gap(2).children(|ui| {
                    for &emoji in row {
                        let clicked = ui
                            .stack()
                            .size(side, side)
                            .center()
                            .rounded_md()
                            .hover(|s| s.bg(t.muted))
                            .active(|s| s.bg(t.accent.alpha(0.14)))
                            .children(|ui| {
                                ui.text(emoji).text_size(19);
                                ui.button("")
                                    .link()
                                    .absolute()
                                    .inset(0)
                                    .aria_label(emoji)
                                    .tooltip(emoji)
                                    .clicked()
                            });
                        if clicked {
                            choice = Some(emoji.to_owned());
                        }
                    }
                });
            }
        });
    });
    choice
}

fn favorites_panel(ui: &mut Ui<'_>, items: &mut Vec<Pending>, draft: &mut Draft, bottom: bool) {
    let t = ui.theme();
    ui.row().w_fill().px(8).py(6).children(|ui| {
        ui.text("本次登录有效 · 点击添加至草稿").text_sm().muted();
    });
    ui.row().w_fill().h(1).bg(t.border);
    if items.is_empty() {
        ui.column().fill().center().gap(8).p(16).children(|ui| {
            ui.icon(IconName::Star)
                .size(28)
                .text_color(t.muted_foreground);
            ui.text("打开图片预览，选择「收藏表情」")
                .text_sm()
                .muted()
                .text_align(Align::Center);
        });
        return;
    }
    let avail = ui.available_width();
    let (cols, side) = stickers::grid_metrics(avail, bottom);
    let mut clicked = None;
    let mut remove = None;
    ui.scroll().fill().children(|ui| {
        ui.column().w_fill().p(6).gap(4).children(|ui| {
            let mut idx = 0usize;
            for row in items.chunks(cols) {
                ui.row().w_fill().gap(4).children(|ui| {
                    for item in row {
                        let i = idx;
                        idx += 1;
                        let title = format!("收藏表情 {}", i + 1);
                        ui.key(("fav-sticker", i), |ui| {
                            let hit =
                                stickers::image_tile(ui, item.thumbnail.as_ref(), side, &title);
                            if hit.clicked() {
                                clicked = Some(i);
                            }
                            ui.context_menu(&hit).children(|ui| {
                                if ui.menu_item("发送到草稿").icon(IconName::Send).clicked() {
                                    clicked = Some(i);
                                }
                                ui.menu_separator();
                                if ui
                                    .menu_item(format!("移除收藏 {}", i + 1))
                                    .icon(IconName::Trash)
                                    .danger()
                                    .clicked()
                                {
                                    remove = Some(i);
                                }
                            });
                        });
                    }
                });
            }
        });
    });
    if let Some(i) = remove {
        items.remove(i);
        return;
    }
    if let Some(i) = clicked {
        let result = draft
            .attachments
            .append(std::iter::once(Ok(items[i].bytes.clone())));
        draft.attached(ui, result);
    }
}

fn header_tab(ui: &mut Ui<'_>, label: &str, active: bool, height: f32) -> bool {
    let t = ui.theme();
    let fg = if active { t.accent } else { t.muted_foreground };
    ui.stack()
        .h(height)
        .px(6)
        .center()
        .hover(|s| s.bg(t.muted.alpha(0.5)))
        .children(|ui| {
            ui.text(label)
                .text_size(if height <= 38.0 { 13 } else { 14 })
                .text_color(fg)
                .when(active, |el| el.font_semibold());
            if active {
                ui.row()
                    .absolute()
                    .left(4)
                    .right(4)
                    .bottom(0)
                    .h(2)
                    .bg(t.accent);
            }
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .aria_label(label)
                .clicked()
        })
}

/// 渲染表情与贴图面板主体，并处理向输入框插入文本/超级表情及关闭动作。
/// 面板同时需要共享收藏库、草稿、编辑器响应和布局方向；保持显式参数比再包一层临时结构更直观。
#[allow(clippy::too_many_arguments)]
pub fn show_panel(
    ui: &mut Ui<'_>,
    account: usize,
    online_uid: Option<i64>,
    scope: Option<&stickers::Scope>,
    store: &mut Favorites,
    draft: &mut Draft,
    editor: Option<Response>,
    bottom: bool,
) -> (bool, Option<(Option<i64>, IcaCommand)>) {
    let window = ui.window();
    let t = ui.theme();
    let sidebar_bg = if t.is_dark() {
        Color::hex(0x0d0e0f)
    } else {
        t.surface
    };
    let mut picker = ui.local(("sticker-picker", window), Picker::default);
    let sync_supported = scope.is_some_and(|scope| scope.supported);
    let sync_busy = store.stickers.library_for(scope).sync_busy();
    stickers::drain_notice(ui, store.stickers.library_for(scope));
    let mut pending_cmd = None;
    let mut closed = false;
    let mut request_import = false;
    let mut request_new_cat = false;
    let mut request_reload = false;
    let mut request_sync = false;
    let mut open_folder_dir = None;

    let head_h = if bottom { 36.0 } else { 44.0 };
    let header_bg = if t.is_dark() { t.surface } else { t.background };

    ui.column().fill().bg(sidebar_bg).children(|ui| {
        // 每个标签都测量同一个面板。切回贴图时不向刚挂载的网格询问宽度，
        // 否则 CPUI 首次会用整窗宽度，固定尺寸的格子又反过来影响下一轮测量。
        let panel_width = ui.available_width();
        // 顶部标签栏：模仿 Electron 的 .head，单行紧凑，操作收进「⋯」菜单。
        ui.row()
            .w_fill()
            .h(head_h)
            .px(8)
            .gap(2)
            .items_center()
            .bg(header_bg)
            .children(|ui| {
                if picker.tab == StickerTab::Online {
                    if ui
                        .button("返回")
                        .ghost()
                        .small()
                        .icon(IconName::ArrowLeft)
                        .icon_only()
                        .tooltip("返回")
                        .clicked()
                    {
                        picker.tab = picker.previous_tab;
                    }
                    ui.text("表情商城").text_size(14).font_semibold();
                    ui.spacer();
                } else {
                    let tabs = [
                        (
                            StickerTab::Stickers,
                            if picker.public_library && scope.is_some() {
                                "公共贴图"
                            } else {
                                "贴图"
                            },
                        ),
                        (StickerTab::Faces, "表情"),
                        (StickerTab::Roaming, "漫游"),
                        (StickerTab::Emoji, "Emoji"),
                        (StickerTab::Favorites, "收藏"),
                    ];
                    for (tab, label) in tabs {
                        if header_tab(ui, label, picker.tab == tab, head_h) {
                            picker.tab = tab;
                        }
                    }
                    ui.spacer();
                }

                let more = ui
                    .button("更多操作")
                    .ghost()
                    .small()
                    .icon(IconName::More)
                    .icon_only()
                    .tooltip("更多操作")
                    .response();
                ui.dropdown_menu(&more).children(|ui| {
                    if ui.menu_item("导入贴图…").icon(IconName::Plus).clicked() {
                        picker.tab = StickerTab::Stickers;
                        request_import = true;
                    }
                    if ui
                        .menu_item("新建分类…")
                        .icon(IconName::FolderPlus)
                        .clicked()
                    {
                        picker.tab = StickerTab::Stickers;
                        request_new_cat = true;
                    }
                    if ui.menu_item("表情商城").icon(IconName::Search).clicked() {
                        if picker.tab != StickerTab::Online {
                            picker.previous_tab = picker.tab;
                        }
                        picker.tab = StickerTab::Online;
                    }
                    if sync_supported
                        && ui
                            .menu_item(if sync_busy {
                                "同步中…"
                            } else {
                                "同步 Bridge"
                            })
                            .icon(IconName::Sync)
                            .disabled(sync_busy)
                            .clicked()
                    {
                        request_sync = true;
                    }
                    if scope.is_some()
                        && ui
                            .menu_item(if picker.public_library {
                                "切换到账号贴图库"
                            } else {
                                "使用公共贴图库"
                            })
                            .icon(IconName::FolderOpen)
                            .clicked()
                    {
                        picker.public_library = !picker.public_library;
                        picker.tab = StickerTab::Stickers;
                    }
                    ui.menu_separator();
                    if ui
                        .menu_item("打开贴图目录")
                        .icon(IconName::FolderOpen)
                        .clicked()
                    {
                        open_folder_dir = store
                            .stickers
                            .library_for(scope.filter(|_| !picker.public_library))
                            .current_dir();
                    }
                    if ui.menu_item("刷新贴图").icon(IconName::Refresh).clicked() {
                        request_reload = true;
                    }
                });

                if ui
                    .button("关闭表情面板")
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .icon_only()
                    .tooltip("关闭表情面板")
                    .clicked()
                {
                    closed = true;
                }
            });
        ui.row().w_fill().h(1).bg(t.border);

        if request_sync
            && let Some(cmd) = store
                .stickers
                .library_for(scope)
                .manual_sync(sync_supported)
        {
            pending_cmd = Some((online_uid, cmd));
        }
        if let Some(dir) = open_folder_dir {
            crate::media::transfers::open_path_externally(&dir);
        }
        let sort = store.stickers.sticker_sort;
        let library = store
            .stickers
            .library_for(scope.filter(|_| !picker.public_library));
        library.sticker_sort = sort;
        if request_import {
            stickers::trigger_import(ui, library);
        }
        if request_new_cat {
            library.creating_category = true;
        }
        if request_reload {
            library.library_changed();
        }
        if picker.tab != StickerTab::Stickers {
            stickers::handle_import_dialog(ui, library);
        }

        let mut text = None;
        let mut picked_lottie = None;
        match picker.tab {
            StickerTab::Stickers => {
                stickers::show_local_stickers(ui, library, draft, bottom, panel_width, sidebar_bg);
            }
            StickerTab::Faces => {
                (text, picked_lottie) =
                    qq_panel(ui, &mut picker, &store.recent_faces, store.super_face);
            }
            StickerTab::Roaming if !closed => {
                if let Some(cmd) = stickers::show_roaming(
                    ui,
                    &mut store.stickers,
                    draft,
                    account,
                    online_uid.is_some(),
                    store.auto_roaming,
                    bottom,
                ) {
                    pending_cmd = Some((online_uid, cmd));
                }
            }
            StickerTab::Roaming => {}
            StickerTab::Emoji => {
                text = emoji_panel(ui);
            }
            StickerTab::Favorites => {
                favorites_panel(
                    ui,
                    store.sessions.entry(account).or_default(),
                    draft,
                    bottom,
                );
            }
            StickerTab::Online => {
                if let Some(cmd) =
                    stickers::show_online(ui, store.stickers.library_for(scope), scope.is_some())
                {
                    pending_cmd = Some((online_uid, cmd));
                }
            }
        }

        if let Some((face_id, content)) = picked_lottie {
            store.push_recent_face(face_id);
            if let Some(editor) = editor
                && let Some(selection) = ui.text_selection(&editor)
            {
                // 插入真实协议文本并记下显式来源；用户改动正文后不再是这条标记。
                ui.replace_text(&editor, selection.range(), &content);
                draft.insert_super_face(u32::from(face_id), content);
                ui.focus(&editor);
            }
        } else if let Some(text) = text {
            if let Some(id_str) = text
                .strip_prefix("[Face: ")
                .and_then(|rest| rest.strip_suffix(']'))
                && let Ok(face_id) = id_str.parse::<u16>()
            {
                store.push_recent_face(face_id);
            }
            if let Some(editor) = editor
                && let Some(selection) = ui.text_selection(&editor)
            {
                ui.replace_text(&editor, selection.range(), &text);
                ui.focus(&editor);
            }
        }
    });

    ui.local_mut(("sticker-picker", window), Picker::default, |state| {
        *state = picker;
    });

    if closed {
        store.close(window);
        if let Some(editor) = editor {
            ui.focus(&editor);
        }
    }
    (closed, pending_cmd)
}

#[derive(Clone, Copy, Default)]
struct DividerDrag {
    active: bool,
    start_pos: f32,
    start_size: f32,
}

fn splitter(
    ui: &mut Ui<'_>,
    key: (&str, Window),
    size: &mut f32,
    min: f32,
    max: f32,
    vertical: bool,
) {
    let t = ui.theme();
    let mut drag = ui.local(key, DividerDrag::default);
    let hit = if vertical {
        ui.row().w_fill().h(5).py(2).children(|ui| {
            ui.row()
                .fill()
                .bg(if drag.active { t.accent } else { t.border });
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .aria_label("调整表情面板高度")
                .response()
        })
    } else {
        ui.column().w(5).h_fill().px(2).children(|ui| {
            ui.column()
                .fill()
                .bg(if drag.active { t.accent } else { t.border });
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .aria_label("调整表情面板宽度")
                .response()
        })
    };
    if hit.hovered() || drag.active {
        ui.set_cursor(if vertical {
            CursorIcon::ResizeVertical
        } else {
            CursorIcon::ResizeHorizontal
        });
    }
    let pointer = ui
        .input()
        .pointer
        .map(|(x, y)| if vertical { y } else { x });
    if hit.pressed()
        && !drag.active
        && let Some(pos) = pointer
    {
        drag = DividerDrag {
            active: true,
            start_pos: pos,
            start_size: *size,
        };
    }
    if drag.active {
        if ui.input().down {
            if let Some(pos) = pointer {
                *size = (drag.start_size + (drag.start_pos - pos)).clamp(min, max);
            }
        } else {
            drag.active = false;
        }
    }
    ui.local_mut(key, DividerDrag::default, |kept| *kept = drag);
}

/// 在聊天主区域周围挂载表情侧边栏（默认右侧可拖拽分栏；底部模式横向停靠下缘；窄窗回退为抽屉）。
///
/// 无论侧边栏是否展开，主内容始终位于同一容器的首个子节点，保证输入框的控件 ID、
/// 焦点、光标选区、撤销栈与 IME 状态不会在开合侧边栏时重置。
pub fn show_layout(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    content: impl FnOnce(&mut Ui<'_>, &mut Chat),
) {
    let window = ui.window();
    // 偏好每帧同步：确保第一帧打开时布局、排序、超级表情和同步入口都已就绪。
    let reading = chat.preferences.reading();
    let account = chat.rooms[index].account;
    let scope = stickers::Scope::current(chat, account);
    chat.favorites.stickers.sticker_sort = reading.sticker_sort;
    chat.favorites.sticker_panel = reading.sticker_panel;
    chat.favorites.super_face = !reading.disable_super_face;
    chat.favorites.auto_roaming = !chat.preferences.committed_reading().manual_images;

    let open = chat.favorites.is_open(window) && !chat.rooms[index].draft.edit_in_flight();
    let bottom = chat.favorites.sticker_panel == StickerPanelLayout::Bottom;
    let online_uid = (chat.bridge.is_some())
        .then(|| chat.account_uid(account))
        .flatten();
    let (avail_w, avail_h) = (ui.available_width(), ui.window_size().1);
    let mut pending_cmd = None;
    let sheet_key = ("sticker-sheet", window);

    if bottom {
        let docked = open && avail_h >= BOTTOM_SPLIT_MIN_HEIGHT;
        ui.column().fill().children(|ui| {
            ui.column().fill().children(|ui| content(ui, chat));
            if docked {
                let limit = (avail_h - 185.0).clamp(BOTTOM_MIN, BOTTOM_MAX);
                let mut height = chat
                    .favorites
                    .bottom_height
                    .unwrap_or(BOTTOM_DEFAULT)
                    .clamp(BOTTOM_MIN, limit);
                let before = height;
                splitter(
                    ui,
                    ("sticker-drag-v", window),
                    &mut height,
                    BOTTOM_MIN,
                    limit,
                    true,
                );
                if (height - before).abs() > f32::EPSILON {
                    chat.favorites.bottom_height = Some(height);
                }
                ui.column().w_fill().h(height).children(|ui| {
                    let editor = chat.rooms[index].draft.editor;
                    let (_, cmd) = show_panel(
                        ui,
                        account,
                        online_uid,
                        scope.as_ref(),
                        &mut chat.favorites,
                        &mut chat.rooms[index].draft,
                        editor,
                        true,
                    );
                    pending_cmd = cmd;
                });
            }
        });
        if open && !docked {
            if !ui.dialog_dismissed(sheet_key) {
                ui.open_dialog(sheet_key);
            }
            ui.sheet(sheet_key)
                .title("表情与贴图")
                .side(Side::Bottom)
                .size(300)
                .children(|ui| {
                    let editor = chat.rooms[index].draft.editor;
                    let (closed, cmd) = show_panel(
                        ui,
                        account,
                        online_uid,
                        scope.as_ref(),
                        &mut chat.favorites,
                        &mut chat.rooms[index].draft,
                        editor,
                        true,
                    );
                    pending_cmd = cmd;
                    if closed {
                        ui.close_dialog(sheet_key);
                    }
                });
            if ui.dialog_dismissed(sheet_key) || !ui.is_dialog_open(sheet_key) {
                chat.favorites.close(window);
            }
        }
    } else {
        let docked = open && avail_w >= SIDE_SPLIT_MIN_WIDTH;
        ui.row().fill().children(|ui| {
            ui.column().fill().children(|ui| content(ui, chat));
            if docked {
                let limit = (avail_w - 305.0).clamp(SIDEBAR_MIN, SIDEBAR_MAX);
                let mut width = chat
                    .favorites
                    .sidebar_width
                    .unwrap_or(SIDEBAR_DEFAULT)
                    .clamp(SIDEBAR_MIN, limit);
                let before = width;
                splitter(
                    ui,
                    ("sticker-drag-h", window),
                    &mut width,
                    SIDEBAR_MIN,
                    limit,
                    false,
                );
                if (width - before).abs() > f32::EPSILON {
                    chat.favorites.sidebar_width = Some(width);
                }
                ui.column().w(width).h_fill().children(|ui| {
                    let editor = chat.rooms[index].draft.editor;
                    let (_, cmd) = show_panel(
                        ui,
                        account,
                        online_uid,
                        scope.as_ref(),
                        &mut chat.favorites,
                        &mut chat.rooms[index].draft,
                        editor,
                        false,
                    );
                    pending_cmd = cmd;
                });
            }
        });
        if open && !docked {
            if !ui.dialog_dismissed(sheet_key) {
                ui.open_dialog(sheet_key);
            }
            ui.sheet(sheet_key)
                .title("表情与贴图")
                .side(Side::Right)
                .size(320)
                .children(|ui| {
                    let editor = chat.rooms[index].draft.editor;
                    let (closed, cmd) = show_panel(
                        ui,
                        account,
                        online_uid,
                        scope.as_ref(),
                        &mut chat.favorites,
                        &mut chat.rooms[index].draft,
                        editor,
                        false,
                    );
                    pending_cmd = cmd;
                    if closed {
                        ui.close_dialog(sheet_key);
                    }
                });
            if ui.dialog_dismissed(sheet_key) || !ui.is_dialog_open(sheet_key) {
                chat.favorites.close(window);
            }
        }
    }

    if let Some((_, cmd)) = pending_cmd {
        let roaming =
            matches!(&cmd, IcaCommand::SocketApiCall { event, .. } if event == "getRoamingStamp");
        let tracked = match &cmd {
            IcaCommand::SocketApiCallTracked {
                event, request_id, ..
            } => Some((event.clone(), *request_id)),
            _ => None,
        };
        if chat.dispatch_account(account, cmd).is_err() {
            if roaming {
                chat.favorites.stickers.roaming.list_failed(account);
            }
            if let (Some(scope), Some((event, id))) = (&scope, tracked) {
                stickers::command_failed(chat, scope, &event, id);
            }
            ui.request_repaint();
        }
    }
}
