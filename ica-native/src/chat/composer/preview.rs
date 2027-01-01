//! 待发送的原图只在当前会话的预览弹层内解码，不注册成已发送消息。
use crate::chat::composer::{Draft, Favorites, attachment::Pending, toolbar::icon};
use cpui::{Bitmap, CursorIcon, IconName, Ui};

fn fitted(bitmap: &Bitmap, width: f32, height: f32) -> (f32, f32) {
    let (w, h) = bitmap.size();
    let scale = (width / w as f32).min(height / h as f32);
    ((w as f32 * scale).max(1.0), (h as f32 * scale).max(1.0))
}

fn picture(ui: &mut Ui<'_>, item: &Pending, number: usize) -> bool {
    let title = format!("预览图片 {number}");
    ui.stack()
        .size(48, 40)
        .center()
        .rounded_md()
        .overflow_hidden()
        .children(|ui| {
            // 图片在下、透明按钮在上，避免图片装饰拦截点击或悬停底色遮盖预览。
            if let Some(bitmap) = &item.thumbnail {
                let (w, h) = fitted(bitmap, 42.0, 36.0);
                ui.image(bitmap).size(w, h).alt(&title);
            } else {
                ui.icon(IconName::Image).size(24);
            }
            let hit = ui
                .button("")
                .large()
                .w(48)
                .link()
                .aria_label(&title)
                .tooltip(&item.label)
                .response();
            if hit.hovered() {
                ui.set_cursor(CursorIcon::ZoomIn);
            }
            hit.clicked()
        })
}

fn dialog(
    ui: &mut Ui<'_>,
    key: (&str, i64, usize),
    item: &Pending,
    favorites: &mut Favorites,
    account: usize,
) -> bool {
    let mut remove = false;
    ui.dialog(key)
        .title(format_args!("待发送图片 {}", key.2 + 1))
        .children(|ui| {
            // 弹层存活时复用缩放后的位图，不让每个草稿都常驻原始 RGBA。
            let bitmap = ui.local((key, item.bytes.as_ptr()), || {
                let (_, _, bitmap) = super::attachment::preview(&item.bytes, 960).ok()?;
                bitmap
            });
            if let Some(bitmap) = bitmap {
                let max_h = (ui.window_size().1 - 180.0).clamp(60.0, 420.0);
                let (w, h) = fitted(&bitmap, ui.available_width().min(400.0), max_h);
                ui.row().w_fill().justify_center().children(|ui| {
                    ui.image(&bitmap).size(w, h).alt("待发送图片预览");
                });
            } else {
                ui.text("大图暂不能预览，可按原图发送").muted();
            }
            ui.text(&item.label).text_sm().muted();
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("收藏表情").small().clicked() {
                    match favorites.add(account, item.bytes.clone()) {
                        Ok(()) => {
                            ui.toast("已收藏至本次登录的表情面板").success();
                        }
                        Err(error) => {
                            ui.toast(error).warning();
                        }
                    }
                }
                remove = ui.button("移除此图").small().outline().clicked();
                ui.spacer();
                if ui.button("返回编辑").small().primary().clicked() || remove {
                    ui.close_dialog(key);
                }
            });
        });
    remove
}

pub fn show(
    ui: &mut Ui<'_>,
    id: i64,
    draft: &mut Draft,
    favorites: &mut Favorites,
    account: usize,
) -> bool {
    let attachments = &mut draft.attachments;
    if let Some(file) = &attachments.file {
        let label = format!("{} · {} KiB", file.name, file.size.div_ceil(1024));
        let remove = ui
            .row()
            .w_fill()
            .h(50)
            .px(8)
            .gap(8)
            .items_center()
            .bg_muted()
            .rounded_md()
            .children(|ui| {
                ui.icon(IconName::File);
                ui.text(label).text_sm().truncate().w_fill();
                icon(ui, IconName::Close, "移除附件").clicked()
            });
        if remove {
            attachments.file = None;
            draft.retry = false;
        }
        return remove;
    }
    if attachments.images.is_empty() {
        return false;
    }
    let mut remove = None;
    let mut refocus = false;
    ui.row()
        .w_fill()
        .h(50)
        .gap(6)
        .items_center()
        .children(|ui| {
            ui.scroll()
                .flex_row()
                .w_fill()
                .h(50)
                .items_center()
                .gap(6)
                .children(|ui| {
                    for (index, item) in attachments.images.iter().enumerate() {
                        let key = ("draft-photo", id, index);
                        ui.row()
                            .h(42)
                            .pr(2)
                            .items_center()
                            .bg_muted()
                            .rounded_md()
                            .children(|ui| {
                                if picture(ui, item, index + 1) {
                                    ui.open_dialog(key);
                                }
                                if icon(ui, IconName::Close, &format!("移除图片 {}", index + 1))
                                    .clicked()
                                {
                                    remove = Some(index);
                                }
                            });
                        let open = ui.is_dialog_open(key);
                        if dialog(ui, key, item, favorites, account) {
                            remove = Some(index);
                        }
                        refocus |= open && !ui.is_dialog_open(key);
                    }
                });
            let count = attachments.images.len();
            if attachments
                .images
                .iter()
                .any(|item| item.bytes.len() >= 10 << 20)
            {
                ui.text(format_args!("{count} 张 · 大图发送可能较慢"))
                    .text_sm()
                    .muted();
            } else {
                ui.text(format_args!("{count} 张")).text_sm().muted();
            }
        });
    if let Some(index) = remove {
        attachments.images.remove(index);
        draft.retry = false;
    }
    refocus || remove.is_some()
}
