//! 普通聊天原图另存：只在用户确认后下载，并在发布前复查图片归属。

pub mod batch;
pub mod stream;
#[cfg(test)]
mod tests;

use std::{path::PathBuf, time::Duration};

use cpui::{FileDialog, FileDialogOutcome, Ui, Window};
use tokio::{sync::oneshot, task::AbortHandle};

use super::{ChatImageLimit, Remote, Target, picture};
use crate::{
    ica::BridgeHandle,
    model::{Chat, Picture, Room},
};
use stream::{Staged, fetch};

const DEADLINE: Duration = Duration::from_secs(180);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Limit,
    Network,
    Disk,
    Unavailable,
}

impl Error {
    fn text(self, ui: &Ui<'_>) -> &'static str {
        let tr = crate::app::i18n::text(ui);
        match self {
            Self::Limit => tr.chat_image_download_limit,
            Self::Network => tr.chat_original_network_error,
            Self::Disk => tr.chat_original_disk_error,
            Self::Unavailable => tr.chat_original_unavailable,
        }
    }

    fn log(self, stage: &'static str) {
        match self {
            Self::Limit => tracing::debug!(stage, reason = "下载限额", "未另存原图"),
            Self::Unavailable => tracing::debug!(stage, reason = "来源不可用", "未另存原图"),
            Self::Network => tracing::warn!(stage, reason = "下载或刷新失败", "原图另存失败"),
            Self::Disk => tracing::warn!(stage, reason = "磁盘操作失败", "原图另存失败"),
        }
    }
}

pub fn eligible(picture: &Picture) -> bool {
    !picture.sticker
        && !picture.gif
        && picture.external.is_none()
        && picture.remote.as_ref().is_some_and(|remote| {
            Remote::stream_save_allowed(remote)
                || crate::app::demo::images::Sample::for_save(remote).is_some()
        })
}

struct Origin {
    window: Window,
    target: Target,
    uid: i64,
    stem: String,
}

impl Origin {
    fn new(
        chat: &mut Chat,
        window: Window,
        index: usize,
        message: u64,
        slot: usize,
    ) -> Option<Self> {
        let stem = crate::preferences::image_filename_stem(chat, "image");
        let room = chat.rooms.get_mut(index)?;
        let (account, room_id, remote_room) = (room.account, room.id, room.remote_id);
        let pic = picture(room, message, slot).filter(|p| eligible(p))?;
        let stamp = pic.remote.as_ref()?.stamp();
        Some(Self {
            window,
            uid: chat.account_uid(account)?,
            stem,
            target: Target {
                account,
                room: room_id,
                remote_room,
                message,
                index: slot,
                stamp,
            },
        })
    }

    fn room_index(&self, chat: &Chat) -> Option<usize> {
        if chat.account_uid(self.target.account) != Some(self.uid) {
            return None;
        }
        let index = chat.rooms.iter().position(|room| {
            room.account == self.target.account
                && room.id == self.target.room
                && room.remote_id == self.target.remote_room
        })?;
        self.remote(&chat.rooms[index]).map(|_| index)
    }

    fn remote<'a>(&self, room: &'a Room) -> Option<&'a Remote> {
        let pic = room
            .messages
            .iter()
            .find(|m| m.id == self.target.message && !m.hidden && !m.system)?
            .images
            .get(self.target.index)
            .filter(|p| eligible(p))?;
        pic.remote
            .as_ref()
            .filter(|remote| self.target.stamp.matches(remote))
    }
}

pub struct Job {
    result: oneshot::Receiver<Result<Staged, Error>>,
    abort: AbortHandle,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

pub fn spawn(
    runtime: &tokio::runtime::Runtime,
    handle: BridgeHandle,
    remote: Remote,
    directory: PathBuf,
    limit: u64,
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    cached_key: String,
) -> Job {
    let (tx, result) = oneshot::channel();
    let abort = runtime
        .spawn(async move {
            let outcome = if let Ok(result) = tokio::time::timeout(
                DEADLINE,
                fetch(remote, handle, directory, limit, cached_key),
            )
            .await
            {
                if let Err(error) = result {
                    error.log("下载或暂存");
                }
                result
            } else {
                tracing::warn!(stage = "下载或暂存", reason = "任务超时", "原图另存失败");
                Err(Error::Network)
            };
            if tx.send(outcome).is_ok() {
                wake();
            }
        })
        .abort_handle();
    Job { result, abort }
}

enum State {
    Choosing(Origin, u64),
    Saving(Origin, Job),
}

#[derive(Default)]
pub struct Save {
    sequence: u64,
    state: Option<State>,
    notice: Option<(Window, Result<(), Error>)>,
    batch: batch::SaveBatch,
}

pub fn choose(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message: u64, slot: usize) {
    let tr = crate::app::i18n::text(ui);
    if chat.original_save.state.is_some() || chat.original_save.batch.active() {
        ui.toast(tr.chat_original_busy).warning();
        return;
    }
    let Some(origin) = Origin::new(chat, ui.window(), index, message, slot) else {
        ui.toast(tr.chat_original_unavailable).warning();
        return;
    };
    let limit = chat
        .preferences
        .committed_reading()
        .chat_image_limit_bytes();
    if picture(&mut chat.rooms[index], message, slot)
        .and_then(|p| p.image_limit)
        .is_some_and(|failure| {
            matches!(failure, ChatImageLimit::Configured(_)) && failure.blocks(limit)
        })
    {
        ui.toast(tr.chat_image_download_limit).warning();
        return;
    }
    chat.original_save.sequence = chat.original_save.sequence.wrapping_add(1);
    let sequence = chat.original_save.sequence;
    chat.original_save.state = Some(State::Choosing(origin, sequence));
    ui.show_file_dialog(
        ("chat-original-folder", sequence),
        FileDialog::open_folder().title(tr.chat_original_choose),
    );
}

fn start(chat: &mut Chat, origin: &Origin, directory: PathBuf) -> Result<Option<Job>, Error> {
    let index = origin.room_index(chat).ok_or(Error::Unavailable)?;
    let demo = chat.is_demo();
    let room = &mut chat.rooms[index];
    let limit = chat
        .preferences
        .committed_reading()
        .chat_image_limit_bytes();
    if picture(room, origin.target.message, origin.target.index)
        .and_then(|p| p.image_limit)
        .is_some_and(|failure| {
            matches!(failure, ChatImageLimit::Configured(_)) && failure.blocks(limit)
        })
    {
        return Err(Error::Limit);
    }
    let remote = origin.remote(room).ok_or(Error::Unavailable)?.clone();
    if demo {
        let sample =
            crate::app::demo::images::Sample::for_save(&remote).ok_or(Error::Unavailable)?;
        stream::stage_bytes(sample, &directory)?.publish_named(&origin.stem)?;
        return Ok(None);
    }
    let bridge = chat.bridge.as_mut().ok_or(Error::Unavailable)?;
    bridge
        .save_chat_original(room, remote, directory, limit)
        .map(Some)
        .map_err(|_| Error::Unavailable)
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    batch::show(ui, chat);
    let tr = crate::app::i18n::text(ui);
    if chat
        .original_save
        .notice
        .as_ref()
        .is_some_and(|(window, _)| *window == ui.window())
        && let Some((_, result)) = chat.original_save.notice.take()
    {
        match result {
            Ok(()) => {
                ui.toast(tr.chat_original_saved).success();
            }
            Err(error) => {
                ui.toast(error.text(ui)).warning();
            }
        }
    }
    let Some(State::Choosing(origin, sequence)) = &chat.original_save.state else {
        return;
    };
    if origin.window != ui.window() {
        return;
    }
    match ui.file_dialog_outcome(("chat-original-folder", *sequence)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            let Some(State::Choosing(origin, _)) = chat.original_save.state.take() else {
                return;
            };
            if let Some(folder) = paths.first() {
                match start(chat, &origin, folder.clone()) {
                    Ok(Some(job)) => {
                        chat.original_save.state = Some(State::Saving(origin, job));
                        ui.toast(tr.chat_original_saving);
                    }
                    Ok(None) => {
                        ui.toast(tr.chat_original_saved).success();
                    }
                    Err(error) => {
                        ui.toast(error.text(ui)).warning();
                    }
                }
            }
        }
        Some(FileDialogOutcome::Cancelled) => {
            tracing::debug!(stage = "选择目录", reason = "用户取消", "未另存原图");
            chat.original_save.state = None;
        }
        Some(FileDialogOutcome::Unavailable) => {
            tracing::warn!(
                stage = "选择目录",
                reason = "系统对话框不可用",
                "原图另存失败"
            );
            chat.original_save.state = None;
        }
        _ => {}
    }
}

/// 更新已处理账号/消息变更后才收尾。窗口关闭、换号、撤回、隐藏或编辑会丢弃临时文件。
pub fn update(chat: &mut Chat, windows: &[Window]) {
    batch::update(chat, windows);
    let Some(state) = chat.original_save.state.take() else {
        return;
    };
    let origin = match &state {
        State::Choosing(origin, _) | State::Saving(origin, _) => origin,
    };
    if !windows.contains(&origin.window) {
        tracing::debug!(stage = "校验来源", reason = "窗口已关闭", "已取消另存原图");
        return;
    }
    let window = origin.window;
    if origin.room_index(chat).is_none() {
        tracing::debug!(
            stage = "校验来源",
            reason = "账号、会话或原图片已变更",
            "已取消另存原图"
        );
        chat.original_save.notice = Some((window, Err(Error::Unavailable)));
        return;
    }
    let State::Saving(origin, mut job) = state else {
        chat.original_save.state = Some(state);
        return;
    };
    let limit = chat
        .preferences
        .committed_reading()
        .chat_image_limit_bytes();
    let result = match job.result.try_recv() {
        Ok(Ok(staged)) if staged.within_download_limit(limit) => staged
            .publish_named(&origin.stem)
            .inspect_err(|error| error.log("发布")),
        Ok(Ok(staged)) => {
            tracing::debug!(
                stage = "发布",
                reason = "当前下载限额",
                bytes = staged.bytes,
                limit,
                "未另存原图"
            );
            Err(Error::Limit)
        }
        Ok(Err(error)) => Err(error),
        Err(oneshot::error::TryRecvError::Closed) => {
            tracing::warn!(
                stage = "收取后台结果",
                reason = "任务无回执",
                "原图另存失败"
            );
            Err(Error::Network)
        }
        Err(oneshot::error::TryRecvError::Empty) => {
            // 等待时保留窗口与代际；已完成的结果不需要下一张图打开才能收尾。
            chat.original_save.state = Some(State::Saving(origin, job));
            return;
        }
    };
    chat.original_save.notice = Some((window, result));
}
