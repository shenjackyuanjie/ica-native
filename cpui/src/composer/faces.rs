//! 复用原版表情编号与名称。只缓存当前用过的首帧缩略图，不把收藏写入真实配置。
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use crate::composer::{Draft, attachment::Pending, stickers::StickerHub};
use crate::{face_data, ica::IcaCommand, model::MAX_TOTAL_BYTES};
use cpui::{Bitmap, Response, Ui};

pub fn name(id: u16) -> Option<&'static str> {
    face_data::get_face_name(id)
}

pub fn bitmap(id: u16) -> Option<Bitmap> {
    // 子包不在原版清单目录。按需读入仓库自带的 APNG，最多保留一套 36px 静态缩略图。
    static CACHE: OnceLock<HashMap<u16, OnceLock<Option<Bitmap>>>> = OnceLock::new();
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
            let thumb = crate::viewer::decode(&bytes)?
                .thumbnail(36, 36)
                .into_rgba8();
            Bitmap::from_rgba(thumb.width(), thumb.height(), thumb.into_raw())
        })
        .clone()
}

#[derive(Default)]
pub struct Favorites {
    sessions: HashMap<usize, Vec<Pending>>,
    pub stickers: StickerHub,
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
                        if super::toolbar::icon(
                            ui,
                            cpui::IconName::Close,
                            &format!("移除收藏 {}", i + 1),
                        )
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
    let mut pending_cmd = None;
    ui.dialog(key).title("插入表情与贴图").children(|ui| {
        let mut picker = ui.local(key, Picker::default);
        ui.flow().gap(4).children(|ui| {
            for (tab, title) in [
                "QQ 表情",
                "Emoji",
                "收藏表情",
                "本地贴图",
                "漫游表情",
                "在线表情",
            ]
            .into_iter()
            .enumerate()
            {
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
        match picker.tab {
            0 => text = qq(ui, &mut picker),
            1 => {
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
            2 => {
                if favorites(ui, store.sessions.entry(account).or_default(), draft) {
                    ui.close_dialog(key);
                }
            }
            3 => {
                if super::stickers::show_local_stickers(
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
            4 => {
                if super::stickers::show_roaming_or_online(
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
                if super::stickers::show_roaming_or_online(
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
        if let Some(text) = text
            && let Some(selection) = ui.text_selection(editor)
        {
            ui.replace_text(editor, selection.range(), &text);
            ui.close_dialog(key);
        }
        if ui.button("返回输入框").ghost().w_fill().clicked() {
            ui.close_dialog(key);
        }
    });
    (!ui.is_dialog_open(key), pending_cmd)
}
