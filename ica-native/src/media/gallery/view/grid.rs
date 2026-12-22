//! 媒体网格：按月分隔的行、缩略图、标题与作者信息。

use crate::media::gallery::Entry;
use crate::media::gallery::view::Intents;
use crate::media::gallery::view::preview;
use crate::model::Chat;
use cpui::{IconName, Ui};

pub fn show(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    visible: &[Entry],
    online: bool,
    intents: &mut Intents,
) {
    if visible.is_empty() {
        empty(ui);
        return;
    }
    // 相册沿用聊天缓存；只解码可见行，避免长列表在每帧循环挤掉前面的图片。
    ui.list(visible.len())
        .estimated_row_height(88)
        .fill()
        .row_key(|idx| {
            let entry = &visible[idx];
            (
                entry.from_loaded,
                entry.message,
                &entry.remote_msg_id,
                entry.slot,
                idx,
            )
        })
        .show(|ui, idx| row(ui, chat, visible, idx, online, intents));
}

fn empty(ui: &mut Ui<'_>) {
    let theme = ui.theme();
    ui.column().w_fill().py(32).center().gap(8).children(|ui| {
        ui.icon(IconName::Image)
            .size(28)
            .text_color(theme.muted_foreground);
        ui.text("当前筛选下暂无媒体记录").muted();
    });
}

fn row(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    visible: &[Entry],
    idx: usize,
    online: bool,
    intents: &mut Intents,
) {
    let entry = &visible[idx];
    let new_month = idx == 0 || visible[idx - 1].month != entry.month;
    ui.column().w_fill().gap(8).pb(8).children(|ui| {
        if new_month {
            ui.text(&entry.month).font_semibold().text_sm();
        }
        let theme = ui.theme();
        ui.row()
            .w_fill()
            .p(8)
            .gap(10)
            .rounded(8)
            .bg(theme.muted)
            .items_center()
            .children(|ui| {
                thumbnail(ui, chat, entry);
                meta(ui, entry);
                preview::controls(ui, entry, idx, online, intents);
                if !entry.from_loaded
                    && !chat.preferences.committed_reading().manual_images
                    && entry
                        .picture
                        .as_ref()
                        .is_some_and(crate::chat::history::auto_ready)
                {
                    intents.auto.push(idx);
                }
            });
    });
}

fn thumbnail(ui: &mut Ui<'_>, chat: &mut Chat, entry: &Entry) {
    let theme = ui.theme();
    let Some(picture) = &entry.picture else {
        ui.icon(IconName::File).size(28).text_color(theme.accent);
        return;
    };
    let Some(bytes) = picture.display_bytes() else {
        ui.icon(IconName::Image)
            .size(28)
            .text_color(theme.muted_foreground);
        return;
    };
    let Some(bitmap) = chat.thumbnails.get(bytes) else {
        ui.icon(IconName::Image).size(28);
        return;
    };
    let (width, height) = bitmap.size();
    let scale = (64.0 / width.max(height).max(1) as f32).min(1.0);
    ui.image(&bitmap)
        .size(
            (width as f32 * scale).max(24.0),
            (height as f32 * scale).max(24.0),
        )
        .alt(&entry.name);
}

fn meta(ui: &mut Ui<'_>, entry: &Entry) {
    ui.column().w_fill().gap(2).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let sticker = entry
                .picture
                .as_ref()
                .is_some_and(|picture| picture.sticker);
            let kind = if sticker {
                "表情"
            } else {
                entry.kind.label()
            };
            ui.text(format!("[{kind}] {}", entry.name))
                .font_medium()
                .truncate();
            ui.spacer();
            ui.text(&entry.time_label).text_sm().muted();
        });
        let author_line = if entry.from_loaded {
            entry.author.clone()
        } else {
            format!("{} · 远端历史", entry.author)
        };
        ui.text(author_line).text_sm().muted();
    });
}
