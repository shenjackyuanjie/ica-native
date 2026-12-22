//! 预览与大图：行内入口按钮，以及关闭窗口后的查看器、原图加载与原文跳转。

use crate::media::gallery::Entry;
use crate::media::gallery::view::Intents;
use crate::media::viewer::{Open, Origin, Source};
use crate::media::{Quality, Remote, Request};
use crate::model::Chat;
use cpui::Ui;

/// 行内按钮只记录意图；真正的查看器与原图加载在窗口闭包结束后执行。
pub fn controls(ui: &mut Ui<'_>, entry: &Entry, idx: usize, online: bool, intents: &mut Intents) {
    if let Some(pic) = &entry.picture {
        if pic.display_bytes().is_some() {
            if ui.button("查看大图").outline().small().clicked() {
                intents.open_viewer = Some(idx);
            }
        } else if online && (pic.remote.is_some() || pic.external.is_some()) {
            let label = if pic.loading {
                "加载中…"
            } else if pic.remote.is_none() {
                "外链图片"
            } else if pic.error.is_some() {
                "重试加载"
            } else {
                "加载图片"
            };
            if ui
                .button(label)
                .outline()
                .small()
                .disabled(pic.loading)
                .clicked()
            {
                intents.load_pic = Some(idx);
            }
        }
    }
    if ui.button("定位原文").primary().small().clicked() {
        if entry.from_loaded {
            intents.jump_local = Some(entry.message);
        } else {
            intents.jump_remote = Some(entry.remote_msg_id.clone());
        }
    }
}

pub fn open_viewer(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    visible: &[Entry],
    intents: &Intents,
) {
    let Some(entry) = intents.open_viewer.and_then(|i| visible.get(i)) else {
        return;
    };
    let Some(slot) = entry.slot else { return };
    let room = if entry.from_loaded {
        &chat.rooms[index]
    } else {
        &chat.gallery.remote
    };
    let Some(message) = room
        .messages
        .iter()
        .find(|m| m.id == entry.message && m.remote_id == entry.remote_msg_id)
    else {
        return;
    };
    let origin = Origin {
        account: room.account,
        room: room.id,
        message: message.id,
    };
    chat.viewer.open(
        ui,
        Open {
            source: if entry.from_loaded {
                Source::LocalGallery
            } else {
                Source::Gallery
            },
            origin,
            message,
            slot,
        },
        visible
            .iter()
            .filter(|e| e.from_loaded == entry.from_loaded)
            .filter_map(|e| Some((e.message, e.slot?, e.picture.as_ref()?))),
        chat.preferences
            .committed_reading()
            .allow_multiple_image_windows,
    );
}

fn load(chat: &mut Chat, index: usize, local: bool, request: Request) -> Result<(), &'static str> {
    let bridge = chat.bridge.as_mut().ok_or("账号未连接")?;
    if local {
        bridge.load_picture(&mut chat.rooms[index], request)
    } else {
        bridge.load_detached_picture(&mut chat.gallery.loader, &mut chat.gallery.remote, request)
    }
}

const EXTERNAL: &str = "gallery-external";

pub fn load_picture(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    visible: &[Entry],
    intents: &Intents,
) {
    if let Some(entry) = intents.load_pic.and_then(|i| visible.get(i))
        && let Some(slot) = entry.slot
    {
        if let Some(url) = entry
            .picture
            .as_ref()
            .filter(|pic| pic.remote.is_none())
            .and_then(|pic| pic.external.clone())
        {
            chat.gallery.confirm = Some((entry.from_loaded, entry.message, slot, url));
            ui.open_dialog(EXTERNAL);
        } else if let Err(error) = load(
            chat,
            index,
            entry.from_loaded,
            Request {
                message: entry.message,
                index: slot,
                quality: Quality::Original,
            },
        ) {
            ui.toast(error).warning();
        }
    }
    confirm_external(ui, chat, index);
    let quality = if chat.preferences.committed_reading().original_images {
        Quality::Original
    } else {
        Quality::Preview
    };
    for &i in &intents.auto {
        if let Some(entry) = visible.get(i)
            && let Some(slot) = entry.slot
        {
            let _ = load(
                chat,
                index,
                false,
                Request {
                    message: entry.message,
                    index: slot,
                    quality,
                },
            );
        }
    }
}

fn confirm_external(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some((local, message, slot, raw)) = chat.gallery.confirm.as_ref() else {
        return;
    };
    let (local, message, slot) = (*local, *message, *slot);
    let result = ui
        .dialog(EXTERNAL)
        .title("手动显示外部图片？")
        .children(|ui| {
            ui.text("将直接访问以下地址，可能连接本机、内网或第三方服务，请确认来源可信。")
                .w_fill()
                .line_clamp(3);
            ui.text(raw).w_fill().line_clamp(5).selectable();
            (
                ui.button("取消").clicked(),
                ui.button("确认显示").primary().clicked(),
            )
        });
    if result == Some((false, false)) && !ui.dialog_dismissed(EXTERNAL) {
        return;
    }
    if result == Some((false, true)) {
        let room = if local {
            &mut chat.rooms[index]
        } else {
            &mut chat.gallery.remote
        };
        if let Some(pic) = room
            .messages
            .iter_mut()
            .find(|m| m.id == message && !m.system && !m.hidden)
            .and_then(|m| m.images.get_mut(slot))
            && pic.external.as_ref() == Some(raw)
            && let Some(remote) = Remote::parse_external(raw)
        {
            pic.remote = Some(remote);
            if let Err(e) = load(
                chat,
                index,
                local,
                Request {
                    message,
                    index: slot,
                    quality: Quality::Original,
                },
            ) {
                ui.toast(e).warning();
            }
        }
    }
    chat.gallery.confirm = None;
    ui.close_dialog(EXTERNAL);
}
