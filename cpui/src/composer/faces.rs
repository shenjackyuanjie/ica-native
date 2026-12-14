//! 复用原版表情编号与名称。只缓存当前用过的首帧缩略图，不把收藏写入真实配置。
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use crate::composer::{Draft, attachment::Pending, stickers, stickers::StickerHub, toolbar};
use crate::preferences::StickerPanelLayout;
use crate::superface;
use crate::{face_data, ica::IcaCommand, model::MAX_IMAGE_BYTES, model::MAX_TOTAL_BYTES};
use cpui::{Bitmap, Response, Side, Ui};

/// 按表情编号懒加载的缓存表：每个编号第一次用到时才读取或解码，之后常驻。
type Cache<T> = HashMap<u16, OnceLock<Option<T>>>;

pub fn name(id: u16) -> Option<&'static str> {
    face_data::get_face_name(id)
}

/// 仓库自带 assets/face/NNN.apng 的原始字节：按编号懒读、只保留看过的那几张。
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
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../assets/face")
                .join(format!("{id:03}.apng"));
            let bytes = std::fs::read(path).ok()?;
            (bytes.len() <= MAX_IMAGE_BYTES).then(|| Arc::from(bytes))
        })
        .clone()
}

pub fn bitmap(id: u16) -> Option<Bitmap> {
    // 子包不在原版清单目录。按需读入仓库自带的 APNG，最多保留一套 36px 静态缩略图。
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
            let thumb = crate::viewer::decode(&bytes)?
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
            let image = crate::viewer::decode(&bytes)?.into_rgba8();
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
    /// 表情面板布局；由偏好每帧写入，决定居中弹出还是停靠窗口底部。
    pub sticker_panel: StickerPanelLayout,
}

impl Favorites {
    pub fn remove_account(&mut self, account: usize) {
        self.sessions.remove(&account);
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

#[derive(Clone, Default)]
struct Picker {
    tab: usize,
    query: String,
    page: usize,
}

fn tile(ui: &mut Ui<'_>, bitmap: &Bitmap, title: &str) -> bool {
    let (w, h) = bitmap.size();
    let scale = 30.0 / w.max(h) as f32;
    ui.stack()
        .size(38, 38)
        .center()
        .rounded_md()
        .children(|ui| {
            ui.image(bitmap).size(w as f32 * scale, h as f32 * scale);
            ui.button("")
                .w(38)
                .large()
                .link()
                .aria_label(title)
                .tooltip(title)
                .clicked()
        })
}

fn qq(ui: &mut Ui<'_>, picker: &mut Picker) -> Option<String> {
    if ui
        .text_input(&mut picker.query)
        .aria_label("搜索 QQ 表情")
        .placeholder("输入表情名或编号")
        .clearable()
        .changed()
    {
        picker.page = 0;
    }
    let query = picker.query.trim();
    let matches = face_data::all_face_ids()
        .filter(|id| {
            query.is_empty()
                || name(*id).is_some_and(|n| n.contains(query))
                || id.to_string() == query
        })
        .collect::<Vec<_>>();
    if matches.is_empty() {
        ui.text("未找到表情").muted();
        return None;
    }
    let cols = ((ui.available_width() / 42.0) as usize).clamp(4, 10);
    let rows = if ui.window_size().1 < 600.0 { 3 } else { 5 };
    let count = cols * rows;
    let pages = matches.len().div_ceil(count);
    picker.page = picker.page.min(pages - 1);
    let mut choice = None;
    ui.column().gap(4).children(|ui| {
        for row in matches[picker.page * count..].chunks(cols).take(rows) {
            ui.row().gap(4).children(|ui| {
                for &id in row {
                    let title = format!("{} · {id}", name(id).unwrap_or("QQ 表情"));
                    let clicked = if let Some(bitmap) = bitmap(id) {
                        tile(ui, &bitmap, &title)
                    } else {
                        ui.button(id).w(38).ghost().tooltip(title).clicked()
                    };
                    if clicked {
                        choice = Some(format!("[Face: {id}]"));
                    }
                }
            });
        }
    });
    pager(ui, picker, pages);
    choice
}

fn pager(ui: &mut Ui<'_>, picker: &mut Picker, pages: usize) {
    ui.row().w_fill().items_center().children(|ui| {
        if ui
            .button("上一页")
            .small()
            .disabled(picker.page == 0)
            .clicked()
        {
            picker.page -= 1;
        }
        ui.spacer();
        ui.text(format_args!("{} / {pages}", picker.page + 1))
            .muted();
        ui.spacer();
        if ui
            .button("下一页")
            .small()
            .disabled(picker.page + 1 == pages)
            .clicked()
        {
            picker.page += 1;
        }
    });
}

/// 超级表情面板：只列有超级表情形态的 QQ 表情，点击生成真实的 QLottie 发送标记。
fn lottie(ui: &mut Ui<'_>, picker: &mut Picker) -> Option<(u16, String)> {
    let faces = superface::faces().collect::<Vec<_>>();
    let cols = ((ui.available_width() / 42.0) as usize).clamp(4, 10);
    let rows = if ui.window_size().1 < 600.0 { 3 } else { 5 };
    let count = cols * rows;
    let pages = faces.len().div_ceil(count);
    picker.page = picker.page.min(pages - 1);
    let mut choice = None;
    ui.column().gap(4).children(|ui| {
        for row in faces[picker.page * count..].chunks(cols).take(rows) {
            ui.row().gap(4).children(|ui| {
                for &id in row {
                    let title = format!("{} · 超级表情", name(id).unwrap_or("QQ 表情"));
                    let clicked = if let Some(bitmap) = bitmap(id) {
                        tile(ui, &bitmap, &title)
                    } else {
                        ui.button(id).w(38).ghost().tooltip(&title).clicked()
                    };
                    if clicked && let Some(content) = superface::content(id) {
                        choice = Some((id, content));
                    }
                }
            });
        }
    });
    pager(ui, picker, pages);
    choice
}

fn favorites(ui: &mut Ui<'_>, items: &mut Vec<Pending>, draft: &mut Draft) -> bool {
    ui.text("本次登录有效 · 点击添加至草稿").text_sm().muted();
    if items.is_empty() {
        ui.text("打开待发送图片预览，选择「收藏表情」。");
        return false;
    }
    let mut clicked = None;
    let mut remove = None;
    ui.scroll().w_fill().h(184).children(|ui| {
        ui.flow().gap(6).children(|ui| {
            for (i, item) in items.iter().enumerate() {
                ui.row()
                    .bg_muted()
                    .rounded_md()
                    .items_center()
                    .children(|ui| {
                        if tile(ui, &item.thumbnail, &format!("收藏表情 {}", i + 1)) {
                            clicked = Some(i);
                        }
                        if toolbar::icon(ui, cpui::IconName::Close, &format!("移除收藏 {}", i + 1))
                            .clicked()
                        {
                            remove = Some(i);
                        }
                    });
            }
        });
    });
    if let Some(i) = remove {
        items.remove(i);
        return false;
    }
    if let Some(i) = clicked {
        let result = draft
            .attachments
            .append(std::iter::once(Ok(items[i].bytes.clone())));
        let ok = result.is_ok();
        draft.attached(ui, result);
        return ok;
    }
    false
}

pub fn show(
    ui: &mut Ui<'_>,
    key: (&str, i64),
    account: usize,
    online_uid: Option<i64>,
    store: &mut Favorites,
    draft: &mut Draft,
    editor: &Response,
) -> (bool, Option<(Option<i64>, IcaCommand)>) {
    if !ui.is_dialog_open(key) {
        return (false, None);
    }
    let super_face = store.super_face;
    let bottom = store.sticker_panel == StickerPanelLayout::Bottom;
    let mut pending_cmd = None;
    let panel = |ui: &mut Ui<'_>| {
        let mut picker = ui.local(key, Picker::default);
        // 关闭超级表情时不出现入口；残留的旧页签回到普通 QQ 表情。
        if !super_face && picker.tab == 1 {
            picker.tab = 0;
        }
        ui.flow().gap(4).children(|ui| {
            let tabs = [
                (0, "QQ 表情"),
                (1, "超级表情"),
                (2, "Emoji"),
                (3, "收藏表情"),
                (4, "本地贴图"),
                (5, "漫游表情"),
                (6, "在线表情"),
            ];
            for (tab, title) in tabs {
                if tab == 1 && !super_face {
                    continue;
                }
                if ui
                    .button(title)
                    .small()
                    .when(tab == picker.tab, |b| b.primary())
                    .clicked()
                {
                    picker.tab = tab;
                }
            }
        });
        let mut text = None;
        let mut picked_lottie = None;
        match picker.tab {
            0 => text = qq(ui, &mut picker),
            1 => picked_lottie = lottie(ui, &mut picker),
            2 => {
                ui.flow().gap(4).children(|ui| {
                    for emoji in [
                        "😀", "😂", "🥰", "😎", "🤔", "🤣", "😭", "😅", "👍", "🙏", "🎉", "❤️",
                        "☕", "👌", "🌙", "✨", "🐱", "🌸",
                    ] {
                        if ui.button(emoji).w(38).ghost().clicked() {
                            text = Some(emoji.into());
                        }
                    }
                });
            }
            3 => {
                if favorites(ui, store.sessions.entry(account).or_default(), draft) {
                    ui.close_dialog(key);
                }
            }
            4 => {
                if stickers::show_local_stickers(
                    ui,
                    &mut store.stickers,
                    draft,
                    online_uid,
                    account,
                    &mut pending_cmd,
                ) {
                    ui.close_dialog(key);
                }
            }
            5 => {
                if stickers::show_roaming_or_online(
                    ui,
                    &mut store.stickers,
                    draft,
                    online_uid,
                    false,
                    &mut pending_cmd,
                ) {
                    ui.close_dialog(key);
                }
            }
            _ => {
                if stickers::show_roaming_or_online(
                    ui,
                    &mut store.stickers,
                    draft,
                    online_uid,
                    true,
                    &mut pending_cmd,
                ) {
                    ui.close_dialog(key);
                }
            }
        }
        ui.local_mut(key, Picker::default, |state| *state = picker);
        if let Some((face_id, content)) = picked_lottie
            && let Some(selection) = ui.text_selection(editor)
        {
            // 插入真实协议文本并记下显式来源；用户改动正文后不再是这条标记。
            ui.replace_text(editor, selection.range(), &content);
            draft.insert_super_face(u32::from(face_id), content);
            ui.close_dialog(key);
        } else if let Some(text) = text
            && let Some(selection) = ui.text_selection(editor)
        {
            ui.replace_text(editor, selection.range(), &text);
            ui.close_dialog(key);
        }
        if ui.button("返回输入框").ghost().w_fill().clicked() {
            ui.close_dialog(key);
        }
    };
    if bottom {
        ui.sheet(key)
            .title("插入表情与贴图")
            .side(Side::Bottom)
            .size(420)
            .children(panel);
    } else {
        ui.dialog(key).title("插入表情与贴图").children(panel);
    }
    (!ui.is_dialog_open(key), pending_cmd)
}
