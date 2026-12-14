//! 预览与大图：行内入口按钮，以及关闭窗口后的查看器、原图加载与原文跳转。

use crate::media::gallery::Entry;
use crate::media::gallery::view::Intents;
use crate::media::viewer::Origin;
use crate::model::Chat;
use cpui::Ui;

/// 行内按钮只记录意图；真正的查看器与原图加载在窗口闭包结束后执行。
pub fn controls(ui: &mut Ui<'_>, entry: &Entry, online: bool, intents: &mut Intents) {
    if let (Some(picture), Some(message_id), Some(slot)) =
        (&entry.picture, entry.local_msg_id, entry.slot)
    {
        if picture.display_bytes().is_some() {
            if ui.button("查看大图").outline().small().clicked() {
                intents.open_viewer = Some((message_id, slot));
            }
        } else if picture.remote.is_some() && online {
            let label = if picture.loading {
                "加载中…"
            } else {
                "加载图片"
            };
            if ui
                .button(label)
                .outline()
                .small()
                .disabled(picture.loading)
                .clicked()
            {
                intents.load_pic = Some((message_id, slot));
            }
        }
    }
    if ui.button("定位原文").primary().small().clicked() {
        if let Some(id) = entry.local_msg_id {
            intents.jump_local = Some(id);
        } else if !entry.remote_msg_id.is_empty() {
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
    let Some((message_id, slot)) = intents.open_viewer else {
        return;
    };
    let Some(message) = chat.rooms[index]
        .messages
        .iter()
        .find(|message| message.id == message_id)
    else {
        return;
    };
    let origin = Origin {
        account: chat.rooms[index].account,
        room: chat.rooms[index].id,
        message: message.id,
    };
    chat.viewer.open(
        ui,
        origin,
        message,
        slot,
        visible
            .iter()
            .filter_map(|entry| Some((entry.local_msg_id?, entry.slot?, entry.picture.as_ref()?))),
    );
}

pub fn load_picture(chat: &mut Chat, index: usize, intents: &Intents) {
    if let Some((message_id, slot)) = intents.load_pic {
        chat.load_picture(index, message_id, slot);
    }
}
