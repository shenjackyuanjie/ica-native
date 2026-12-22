//! 打开预览才升级原图；左右翻页只浏览缓存，避免扫过相册触发整批下载。

use crate::media::viewer::{
    Origin, Source, archived, cached_original, open_image_path, opened::Opened,
};
use crate::{
    chat::history::can_force_preview,
    media::{Quality, Request, Stamp},
    model::{Chat, Picture, Room},
};
use cpui::{Ui, Window};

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

    pub fn picture<'a>(
        &self,
        rooms: &'a [Room],
        origin: Origin,
        slot: usize,
    ) -> Option<&'a Picture> {
        origin
            .find(rooms)?
            .images
            .get(slot)
            .filter(|pic| self.matches(pic) && pic.preview.is_some())
    }

    pub fn can_save_original(&self) -> bool {
        self.stream_save_allowed
            && matches!(
                self.image_limit,
                Some(
                    crate::media::ChatImageLimit::PreviewMemory
                        | crate::media::ChatImageLimit::DecodeBudget
                        | crate::media::ChatImageLimit::OriginalNotPreviewable
                        | crate::media::ChatImageLimit::ArchivedOriginal
                        | crate::media::ChatImageLimit::LocalPreview
                )
            )
    }

    pub fn cached(&self) -> bool {
        self.stream_save_allowed && self.image_limit.is_some_and(archived::cached_limit)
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
fn request(chat: &mut Chat, window: Window, force: bool) -> Result<(), &'static str> {
    let demo = chat.is_demo();
    let reading = chat.preferences.committed_reading();
    let download_limit = reading.chat_image_limit_bytes();
    let Some(view) = chat.viewer.get_mut(window) else {
        return Ok(());
    };
    let Some(Opened {
        origin,
        slot,
        preview: Some(preview),
        ..
    }) = &mut view.opened
    else {
        return Ok(());
    };
    if preview.loading {
        return Ok(());
    }
    let (room, loader) = match view.source {
        Source::Chat | Source::LocalGallery => chat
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
    let pic = preview
        .picture(std::slice::from_ref(room), *origin, *slot)
        .ok_or("图片已失效")?;
    if force {
        // 强制显示只复用聊天的账号鉴权和一次性 QQ 下载策略，不进入相册/转发加载器。
        if !view.source.uses_chat() || !can_force_preview(pic, download_limit) {
            return Ok(());
        }
    } else if pic
        .image_limit
        .is_some_and(|failure| failure.blocks(download_limit))
    {
        return Ok(());
    }
    if !pic.loading {
        let request = Request {
            message: origin.message,
            index: *slot,
            quality: Quality::Original,
        };
        if demo && !force {
            crate::app::demo::images::load(room, request, download_limit)
                .ok_or("演示原图不可用")?;
            if let Some(opened) = &mut view.opened {
                opened.refresh(std::slice::from_ref(room));
            }
            return Ok(());
        }
        let bridge = chat.bridge.as_mut().ok_or("当前不在线")?;
        if force {
            bridge.force_picture_preview(room, request)?;
        } else if let Some(loader) = loader {
            bridge.load_detached_picture(loader, room, request)?;
        } else {
            bridge.load_picture_with_limit(room, request, Some(reading), true)?;
        }
    }
    preview.loading = preview
        .picture(std::slice::from_ref(room), *origin, *slot)
        .is_some_and(|pic| pic.loading);
    Ok(())
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, window: Window) {
    let Some(source) = chat.viewer.get(window).map(|image| image.source) else {
        return;
    };
    let rooms = match source {
        Source::Chat | Source::LocalGallery => chat.rooms.as_slice(),
        Source::Gallery => std::slice::from_ref(&chat.gallery.remote),
        Source::Forward(source) => {
            let Some(room) = chat.forward.image_room(source) else {
                chat.viewer.close(window, &mut chat.preferences);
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
    chat.viewer.draw(window, ui, rooms, reading, download_limit);
    let Some(view) = chat.viewer.get_mut(window) else {
        return;
    };
    if view.closing {
        chat.viewer.close(window, &mut chat.preferences);
        return;
    }
    let request_original = std::mem::take(&mut view.request_original);
    let force_preview = std::mem::take(&mut view.force_preview);
    let request_system = std::mem::take(&mut view.request_archived_system);
    let save_original = std::mem::take(&mut view.request_save_original);
    let locate_requested = std::mem::take(&mut view.locate);
    let save = view.request_save.take();
    if force_preview {
        if let Err(error) = request(chat, window, true) {
            ui.toast(error).warning();
        }
        ui.request_repaint();
    } else if request_original || request_system {
        let cache_target = view.opened.as_ref().and_then(|opened| {
            let preview = opened
                .preview
                .as_ref()
                .filter(|p| source.uses_chat() && p.cached())?;
            let pic = opened.origin.find(&chat.rooms)?.images.get(opened.slot)?;
            preview.matches(pic).then_some((opened.origin, opened.slot))
        });
        if let Some((origin, slot)) = cache_target {
            match (request_system, cached_original(chat, origin, slot)) {
                (true, Some(path)) => {
                    if let Err(error) = open_image_path(&path) {
                        ui.toast(error).warning();
                    }
                }
                (false, Some(path)) => {
                    if let Some(view) = chat.viewer.get_mut(window) {
                        view.archived.load(ui, path);
                    }
                }
                (_, None) => {
                    if let Some(view) = chat.viewer.get_mut(window) {
                        view.archived = archived::View::Unavailable;
                    }
                    ui.toast("原图已不在缓存，可另存时重新下载").warning();
                }
            }
        } else if request_original && let Err(error) = request(chat, window, false) {
            ui.toast(error).warning();
        }
        ui.request_repaint();
    }
    if let Some(ext) = save {
        let stem = crate::preferences::image_filename_stem(chat, "ica-image");
        if let Some(view) = chat.viewer.get_mut(window) {
            view.choose_save(ui, format!("{stem}.{ext}"));
        }
    }
    let Some(opened) = chat
        .viewer
        .get(window)
        .and_then(|image| image.opened.as_ref())
    else {
        return;
    };
    let (origin, slot) = (opened.origin, opened.slot);
    if save_original
        && source.uses_chat()
        && let Some(index) = chat
            .rooms
            .iter()
            .position(|room| room.account == origin.account && room.id == origin.room)
    {
        crate::media::original_save::choose(ui, chat, index, origin.message, slot);
    }
    if locate_requested && locate(ui, chat, source, origin) {
        chat.viewer.close(window, &mut chat.preferences);
    }
}

/// 跳回主窗的消息位置。原会话关闭或消息已不在本地时只提示，不改动当前选中会话。
pub fn locate(ui: &mut Ui<'_>, chat: &mut Chat, source: Source, origin: Origin) -> bool {
    if matches!(source, Source::Forward(_)) {
        return false;
    }
    if source == Source::Gallery {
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
            return true;
        }
        return false;
    }
    let Some((index, message)) = crate::media::viewer::locate_target(&chat.rooms, origin) else {
        ui.toast("原消息已不在本地会话中").warning();
        return false;
    };
    chat.select(index);
    chat.history.jump_to_message(chat.rooms[index].id, message);
    ui.close_window();
    ui.request_repaint();
    true
}
