//! 打开预览才升级原图；左右翻页只浏览缓存，避免扫过相册触发整批下载。

use crate::media::viewer::{Source, opened::Opened};
use crate::{
    media::{Quality, Request, Stamp},
    model::{Chat, Picture},
};
use cpui::Ui;

pub struct Preview {
    stamp: Stamp,
    loading: bool,
    error: Option<&'static str>,
    image_limit: Option<crate::media::ChatImageLimit>,
    stream_save_allowed: bool,
}

impl Preview {
    pub fn new(pic: &Picture) -> Option<Self> {
        pic.preview.as_ref()?;
        Some(Self {
            stamp: pic.remote.as_ref()?.stamp(),
            loading: pic.loading,
            error: pic.error,
            image_limit: pic.image_limit,
            stream_save_allowed: crate::media::original_save::eligible(pic),
        })
    }

    pub fn matches(&self, pic: &Picture) -> bool {
        pic.remote
            .as_ref()
            .is_some_and(|remote| self.stamp.matches(remote))
    }

    pub fn can_save_original(&self) -> bool {
        self.stream_save_allowed
            && matches!(
                self.image_limit,
                Some(
                    crate::media::ChatImageLimit::PreviewMemory
                        | crate::media::ChatImageLimit::OriginalNotPreviewable
                        | crate::media::ChatImageLimit::ArchivedOriginal
                        | crate::media::ChatImageLimit::LocalPreview
                )
            )
    }

    pub fn controls(&self, ui: &mut Ui<'_>, download_limit: u64) -> bool {
        if self.loading {
            ui.spinner();
            ui.text("正在加载原图").text_sm();
            false
        } else if let Some(failure) = self.image_limit {
            if failure.blocks(download_limit) {
                ui.text(failure.message(ui)).text_sm().muted();
                false
            } else {
                ui.button(crate::app::i18n::text(ui).chat_image_load_after_increase)
                    .small()
                    .clicked()
            }
        } else if let Some(reason) = self.error {
            ui.button("重试原图").small().tooltip(reason).clicked()
        } else {
            ui.button("查看原图").small().clicked()
        }
    }
}

/// 即使用户切换账号、会话排序变化，也只使用打开时的消息和图片代际。
fn request(chat: &mut Chat) -> Result<(), &'static str> {
    let demo = chat.is_demo();
    let reading = chat.preferences.committed_reading();
    let download_limit = reading.chat_image_limit_bytes();
    let Some(Opened {
        origin,
        slot,
        preview: Some(preview),
        ..
    }) = &mut chat.viewer.opened
    else {
        return Ok(());
    };
    if preview.loading {
        return Ok(());
    }
    let (room, loader) = match chat.viewer.source {
        Source::Chat => chat
            .rooms
            .iter_mut()
            .find(|room| room.account == origin.account && room.id == origin.room)
            .map(|room| (room, None)),
        Source::Gallery => Some((&mut chat.gallery.remote, Some(&mut chat.gallery.loader))),
        Source::Forward(source) => chat
            .forward
            .image_room_mut(source)
            .map(|(room, loader)| (room, Some(loader))),
    }
    .filter(|(room, _)| room.account == origin.account && room.id == origin.room)
    .ok_or("原会话已关闭")?;
    let picture = |room: &crate::model::Room| {
        room.messages
            .iter()
            .find(|m| m.id == origin.message && !m.hidden && !m.system)
            .and_then(|m| m.images.get(*slot))
            .filter(|p| preview.matches(p) && p.preview.is_some())
            .map(|p| (p.loading, p.image_limit))
    };
    let (loading, limit) = picture(room).ok_or("图片已失效")?;
    if limit.is_some_and(|failure| failure.blocks(download_limit)) {
        return Ok(());
    }
    if !loading {
        let request = Request {
            message: origin.message,
            index: *slot,
            quality: Quality::Original,
        };
        if demo {
            crate::app::demo::images::load(room, request, download_limit)
                .ok_or("演示原图不可用")?;
            if let Some(opened) = &mut chat.viewer.opened {
                opened.refresh(std::slice::from_ref(room));
            }
            return Ok(());
        }
        let bridge = chat.bridge.as_mut().ok_or("当前不在线")?;
        if let Some(loader) = loader {
            bridge.load_detached_picture(loader, room, request)?;
        } else {
            bridge.load_picture_with_limit(room, request, Some(reading), true)?;
        }
    }
    preview.loading = picture(room).is_some_and(|(loading, _)| loading);
    Ok(())
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let rooms = match chat.viewer.source {
        Source::Chat => chat.rooms.as_slice(),
        Source::Gallery => std::slice::from_ref(&chat.gallery.remote),
        Source::Forward(source) => {
            let Some(room) = chat.forward.image_room(source) else {
                chat.viewer.opened = None;
                chat.viewer.persist_observed_window(&mut chat.preferences);
                ui.close_window();
                return;
            };
            std::slice::from_ref(room)
        }
    };
    let reading = chat.preferences.reading();
    let download_limit = chat
        .preferences
        .committed_reading()
        .chat_image_limit_bytes();
    chat.viewer.show(ui, rooms, reading, download_limit);
    chat.viewer.save_window_if_requested(&mut chat.preferences);
    if std::mem::take(&mut chat.viewer.request_original) {
        if let Err(error) = request(chat) {
            ui.toast(error).warning();
        }
        ui.request_repaint();
    }
    if std::mem::take(&mut chat.viewer.request_save_original)
        && matches!(chat.viewer.source, Source::Chat)
        && let Some(opened) = &chat.viewer.opened
        && let Some(index) = chat
            .rooms
            .iter()
            .position(|room| room.account == opened.origin.account && room.id == opened.origin.room)
    {
        crate::media::original_save::choose(ui, chat, index, opened.origin.message, opened.slot);
    }
    if std::mem::take(&mut chat.viewer.locate) {
        locate(ui, chat);
    }
}

/// 跳回主窗的消息位置。原会话关闭或消息已不在本地时只提示，不改动当前选中会话。
pub fn locate(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(origin) = chat.viewer.opened.as_ref().map(|opened| opened.origin) else {
        return;
    };
    if matches!(chat.viewer.source, Source::Forward(_)) {
        return;
    }
    if chat.viewer.source == Source::Gallery {
        if let Some(msg) = origin.find(std::slice::from_ref(&chat.gallery.remote))
            && let Some(index) = chat
                .rooms
                .iter()
                .position(|r| r.account == origin.account && r.id == origin.room)
        {
            let remote = msg.remote_id.clone();
            chat.gallery.open = false;
            chat.select(index);
            crate::chat::lookup::jump_remote(chat, index, remote);
            ui.close_window();
            ui.request_repaint();
        }
        return;
    }
    let Some((index, message)) = crate::media::viewer::locate_target(&chat.rooms, origin) else {
        ui.toast("原消息已不在本地会话中").warning();
        return;
    };
    chat.select(index);
    chat.history.jump_to_message(chat.rooms[index].id, message);
    ui.close_window();
    ui.request_repaint();
}
