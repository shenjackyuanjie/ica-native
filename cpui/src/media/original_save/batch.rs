//! 将用户选中的图片逐张保存，网络下载复用聊天原图的来源限制和暂存机制。

use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, Weak},
};

use cpui::{FileDialog, FileDialogOutcome, Ui, Waker, Window};
use tokio::sync::oneshot::{self, error::TryRecvError};

use super::{
    Error, Job,
    stream::{self, Staged},
};
use crate::{
    app::demo::images::Sample,
    chat::message_ops::Selection,
    media::{ChatImageLimit, Remote, Stamp},
    model::{Chat, Picture, Room},
};

pub fn can_save(pic: &Picture) -> bool {
    pic.bytes.is_some() || Sample::of(pic).is_some() || remote_source(pic).is_some()
}

fn remote_source(pic: &Picture) -> Option<&Remote> {
    pic.remote
        .as_ref()
        .filter(|remote| pic.external.is_none() && remote.stream_save_allowed())
}

enum Source {
    Loaded(Weak<[u8]>),
    Remote(Stamp),
}

struct Image {
    message: u64,
    slot: usize,
    source: Source,
}

impl Image {
    fn new(message: u64, slot: usize, pic: &Picture) -> Option<Self> {
        let source = if let Some(bytes) = &pic.bytes {
            Source::Loaded(Arc::downgrade(bytes))
        } else if Sample::of(pic).is_some() || remote_source(pic).is_some() {
            Source::Remote(pic.remote.as_ref()?.stamp())
        } else {
            return None;
        };
        Some(Self {
            message,
            slot,
            source,
        })
    }

    fn find<'a>(&self, room: &'a Room) -> Option<&'a Picture> {
        let msg = room
            .messages
            .iter()
            .find(|msg| msg.id == self.message && Selection::selectable(msg))?;
        let pic = msg.images.get(self.slot)?;
        let current = match &self.source {
            Source::Loaded(original) => pic
                .bytes
                .as_ref()
                .is_some_and(|bytes| original.ptr_eq(&Arc::downgrade(bytes))),
            Source::Remote(stamp) => pic
                .remote
                .as_ref()
                .is_some_and(|remote| stamp.matches(remote)),
        };
        current.then_some(pic)
    }
}

struct Batch {
    window: Window,
    account: usize,
    room: i64,
    remote_room: i64,
    uid: Option<i64>,
    sequence: u64,
    selection: HashSet<u64>,
    images: VecDeque<Image>,
    saved: usize,
    skipped: usize,
}

impl Batch {
    fn index(&self, chat: &Chat) -> Option<usize> {
        (chat.account_uid(self.account) == self.uid).then_some(())?;
        chat.rooms.iter().position(|room| {
            (room.account, room.id, room.remote_id) == (self.account, self.room, self.remote_room)
        })
    }
}

enum Flight {
    Remote(Job),
    Local(oneshot::Receiver<Result<Staged, Error>>),
}

impl Flight {
    fn receive(&mut self) -> Result<Result<Staged, Error>, TryRecvError> {
        match self {
            Self::Remote(job) => job.result.try_recv(),
            Self::Local(receiver) => receiver.try_recv(),
        }
    }
}

struct Running {
    directory: PathBuf,
    wake: Waker,
    flight: Option<(Image, Flight)>,
}

enum State {
    Choosing(Batch),
    Saving(Batch, Running),
}

#[derive(Default)]
pub struct SaveBatch {
    state: Option<State>,
    notice: Option<(Window, usize, usize)>,
}

impl SaveBatch {
    pub fn active(&self) -> bool {
        self.state.is_some()
    }
}

pub fn choose(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    if chat.original_save.state.is_some() || chat.original_save.batch.active() {
        ui.toast("上一项图片保存仍在处理").warning();
        return;
    }
    let room = &chat.rooms[index];
    let mut skipped = 0;
    let images: VecDeque<_> = room
        .messages
        .iter()
        .filter(|msg| Selection::selectable(msg) && room.selection.selected(msg.id))
        .flat_map(|msg| {
            msg.images
                .iter()
                .enumerate()
                .map(move |(slot, pic)| (msg.id, slot, pic))
        })
        .filter_map(|(message, slot, pic)| {
            let image = Image::new(message, slot, pic);
            skipped += usize::from(image.is_none());
            image
        })
        .collect();
    if images.is_empty() {
        ui.toast("所选消息没有可保存的图片；外链需先手动加载")
            .warning();
        return;
    }
    chat.original_save.sequence = chat.original_save.sequence.wrapping_add(1);
    let sequence = chat.original_save.sequence;
    chat.original_save.batch.state = Some(State::Choosing(Batch {
        window: ui.window(),
        account: room.account,
        room: room.id,
        remote_room: room.remote_id,
        uid: chat.account_uid(room.account),
        sequence,
        selection: room.selection.ids.clone(),
        images,
        saved: 0,
        skipped,
    }));
    ui.show_file_dialog(
        ("chat-batch-image-folder", sequence),
        FileDialog::open_folder().title("选择批量存图的目录"),
    );
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    if let Some((window, saved, skipped)) = chat.original_save.batch.notice
        && window == ui.window()
    {
        chat.original_save.batch.notice = None;
        if skipped == 0 {
            ui.toast(format!("已批量保存 {saved} 张图片")).success();
        } else {
            ui.toast(format!("批量存图：已保存 {saved} 张，{skipped} 张未保存"))
                .warning();
        }
    }
    let Some(State::Choosing(batch)) = &chat.original_save.batch.state else {
        return;
    };
    if batch.window != ui.window() {
        return;
    }
    match ui.file_dialog_outcome(("chat-batch-image-folder", batch.sequence)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            let Some(State::Choosing(batch)) = chat.original_save.batch.state.take() else {
                return;
            };
            let (Some(directory), Some(index)) = (paths.first(), batch.index(chat)) else {
                return;
            };
            let running = Running {
                directory: directory.clone(),
                wake: ui.waker(),
                flight: None,
            };
            // 只清除这一批的选择，选择目录期间新勾选的消息保留。
            chat.rooms[index]
                .selection
                .ids
                .retain(|id| !batch.selection.contains(id));
            chat.original_save.batch.state = Some(State::Saving(batch, running));
            ui.toast("正在保存所选图片…");
            ui.request_repaint();
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            chat.original_save.batch.state = None;
        }
        _ => {}
    }
}

fn start(chat: &mut Chat, index: usize, image: &Image, run: &Running) -> Result<Flight, Error> {
    let demo = chat.is_demo();
    let limit = limit(chat);
    let room = &mut chat.rooms[index];
    let pic = image.find(room).ok_or(Error::Unavailable)?;
    if pic.remote.is_some()
        && pic.image_limit.is_some_and(|reason| {
            matches!(reason, ChatImageLimit::Configured(_)) && reason.blocks(limit)
        })
    {
        return Err(Error::Limit);
    }
    let bytes = pic.bytes.clone().or_else(|| {
        demo.then(|| Sample::of(pic).map(|sample| Arc::from(sample.original())))
            .flatten()
    });
    if let Some(bytes) = bytes {
        if pic.remote.is_some() && bytes.len() as u64 > limit {
            return Err(Error::Limit);
        }
        let (tx, result) = oneshot::channel();
        let directory = run.directory.clone();
        let wake = run.wake.clone();
        std::thread::Builder::new()
            .name("ica-batch-image".into())
            .spawn(move || {
                let staged = stream::stage_bytes(&bytes, &directory);
                if tx.send(staged).is_ok() {
                    wake.wake();
                }
            })
            .map_err(|_| Error::Disk)?;
        Ok(Flight::Local(result))
    } else {
        let remote = remote_source(pic).ok_or(Error::Unavailable)?.clone();
        chat.bridge
            .as_mut()
            .ok_or(Error::Unavailable)?
            .save_chat_original(room, remote, run.directory.clone(), limit)
            .map(Flight::Remote)
            .map_err(|_| Error::Unavailable)
    }
}

fn limit(chat: &Chat) -> u64 {
    chat.preferences
        .committed_reading()
        .chat_image_limit_bytes()
}

pub fn update(chat: &mut Chat, windows: &[Window]) {
    let Some(state) = chat.original_save.batch.state.take() else {
        return;
    };
    let (mut batch, mut run) = match state {
        State::Saving(batch, run) => (batch, run),
        State::Choosing(batch) => {
            if windows.contains(&batch.window) && batch.index(chat).is_some() {
                chat.original_save.batch.state = Some(State::Choosing(batch));
            }
            return;
        }
    };
    if !windows.contains(&batch.window) {
        return;
    }
    let Some(index) = batch.index(chat) else {
        let skipped = batch.skipped + batch.images.len() + usize::from(run.flight.is_some());
        chat.original_save.batch.notice = Some((batch.window, batch.saved, skipped));
        return;
    };
    if let Some((image, mut flight)) = run.flight.take() {
        let result = match flight.receive() {
            Err(TryRecvError::Empty) => {
                run.flight = Some((image, flight));
                chat.original_save.batch.state = Some(State::Saving(batch, run));
                return;
            }
            Err(TryRecvError::Closed) => Err(Error::Disk),
            Ok(result) => result,
        };
        if let Ok(result) = result
            && image.find(&chat.rooms[index]).is_some_and(|pic| {
                pic.remote.is_none() || result.within_download_limit(limit(chat))
            })
            && result
                .publish_named(&crate::preferences::image_filename_stem(chat, "ica-image"))
                .is_ok()
        {
            batch.saved += 1;
        } else {
            batch.skipped += 1;
        }
    }
    advance(chat, index, batch, run);
}

fn advance(chat: &mut Chat, index: usize, mut batch: Batch, mut run: Running) {
    while let Some(image) = batch.images.pop_front() {
        match start(chat, index, &image, &run) {
            Ok(flight) => {
                run.flight = Some((image, flight));
                chat.original_save.batch.state = Some(State::Saving(batch, run));
                return;
            }
            Err(_) => batch.skipped += 1,
        }
    }
    chat.original_save.batch.notice = Some((batch.window, batch.saved, batch.skipped));
}
