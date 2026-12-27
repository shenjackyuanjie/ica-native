//! 文件收发、下载队列、URL 刷新、视频卡片与按会话自动下载（C13, D16, D18, D19）。

mod browser_player;
mod queue;
mod quoted;
mod rules;
pub mod storage;
#[cfg(test)]
mod tests;
mod video;
mod video_thumbnail;
mod view;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicU64, mpsc};

use cpui::{AppControl, Waker, Window};
use serde::{Deserialize, Serialize};

use crate::ica::types::files::MessageFile;

pub use queue::{enqueue_flash_batch, on_event, on_renewal, start_chat_download, start_download};
pub use quoted::{
    Attachment as QuotedAttachment, attachments as quoted_attachments,
    request as request_quoted_attachment,
};
pub use rules::{default_download_dir, ensure_rules_loaded, resolve_download_dir};
pub use video::{open_path_externally, play_video, play_video_link, video_link};
pub use video_thumbnail::VideoThumbnails;
pub use view::{FLASH_DIALOG, choose_save_folder, open_manager, show, show_flash_downloads};

pub type Result<T> = std::result::Result<T, &'static str>;

pub const DIALOG: &str = "ica-transfers-manager";
pub const VIDEO_DIALOG: &str = "ica-video-preview";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobStatus {
    ResolvingUrl,
    Queued,
    Downloading,
    Done,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FlashBatch {
    pub id: u64,
    /// 与任务的 Bridge 序号一起识别发起人；序号被复用时不能看到旧登录的文件。
    pub uin: i64,
}

pub struct TransferJob {
    pub id: u64,
    pub account: usize,
    pub flash_batch: Option<FlashBatch>,
    pub file_name: String,
    pub url: Option<String>,
    pub folder: PathBuf,
    pub saved_name: Option<String>,
    pub expected_size: Option<u64>,
    pub progress: Arc<AtomicU64>,
    /// 响应体长度只用于展示；为零表示暂无可靠的总量。
    response_size: Arc<AtomicU64>,
    pub status: JobStatus,
    pub error: Option<String>,
    pub open_after: bool,
    pub rx: Option<mpsc::Receiver<std::result::Result<String, &'static str>>>,
}

impl TransferJob {
    pub fn active(&self) -> bool {
        matches!(
            self.status,
            JobStatus::Queued | JobStatus::Downloading | JobStatus::ResolvingUrl
        )
    }
}

/// 地址解析的排队目标。回包里只有群号，私聊回包连文件 ID 都没有，
/// 所以群可以按群并行，私聊只能按账号串行。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ResolveTarget {
    Group(i64),
    Private,
}

/// 一次等下载地址的请求。回包不带文件 ID，只能靠“同一队列里 FIFO”对应回任务。
#[derive(Clone)]
pub struct PendingResolve {
    pub job_id: u64,
    /// 会话定位键：派发时按它找回本账号的房间，不拼 UIN 走全局派发。
    pub key: crate::directory::Key,
    pub fid: String,
    pub group: bool,
}

impl PendingResolve {
    /// 同一账号同一目标串行排队，避免回包错配到别人的任务。
    pub fn lane(&self) -> (usize, ResolveTarget) {
        let target = if self.group {
            ResolveTarget::Group(self.key.remote.abs())
        } else {
            ResolveTarget::Private
        };
        (self.key.account, target)
    }
}

#[derive(Clone)]
pub struct VideoPreview {
    pub account: usize,
    pub room_id: i64,
    pub remote_room: i64,
    pub remote_msg_id: String,
    pub file: MessageFile,
    pub opening: bool,
    /// 在途的 getMsgNewURL 请求关联号；存在时界面显示刷新中并拒绝重复发送。
    pub refresh_request: Option<u64>,
    /// 发送刷新请求时的连接代际，用于旧桥无 requestId 回包的兜底校验。
    pub refresh_generation: u64,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct RoomDownloadRule {
    pub auto_download: bool,
    pub path: String,
}

#[derive(Default)]
pub struct Transfers {
    next_id: u64,
    waker: Option<Waker>,
    /// 远端刷新请求的递增关联号。
    pub next_request: u64,
    pub jobs: Vec<TransferJob>,
    /// 每个 (账号, 目标) 一条队列，队首是已经派发、正在等回包的那一条。
    pub resolving: HashMap<(usize, ResolveTarget), Vec<PendingResolve>>,
    pub video: Option<VideoPreview>,
    pub video_thumbnails: VideoThumbnails,
    pub rules: HashMap<(usize, i64), RoomDownloadRule>,
    pending_save_as: HashMap<Window, view::SaveAs>,
    pending_quoted_save: Option<quoted::Save>,
    pending_room_dir: HashMap<Window, (usize, i64)>,
    pub rules_loaded: bool,
}

impl Transfers {
    /// 闪传批次连续插入全局队列，按新到旧展示，同批保留 Bridge 返回的顺序。
    pub fn flash_batches(&self, account: usize, uin: i64) -> impl Iterator<Item = &[TransferJob]> {
        self.jobs
            .chunk_by(|a, b| a.flash_batch == b.flash_batch)
            .filter(move |jobs| {
                jobs[0].account == account
                    && jobs[0].flash_batch.is_some_and(|batch| batch.uin == uin)
            })
    }

    fn clear_finished(&mut self) {
        // 进行中的闪传批次保留已完成项，避免总数缩水或丢失其中的失败原因。
        let active_batches: HashSet<_> = self
            .jobs
            .iter()
            .filter(|job| job.active())
            .filter_map(|job| job.flash_batch.map(|batch| batch.id))
            .collect();
        self.jobs.retain(|job| {
            job.active()
                || job
                    .flash_batch
                    .is_some_and(|batch| active_batches.contains(&batch.id))
        });
    }

    pub fn update(&mut self, app: &mut AppControl<'_>) {
        let waker = app.waker();
        self.waker = Some(waker.clone());
        self.pending_save_as
            .retain(|window, _| app.windows().contains(window));
        self.pending_room_dir
            .retain(|window, _| app.windows().contains(window));
        for job in &mut self.jobs {
            if job.status == JobStatus::Downloading
                && let Some(rx) = &job.rx
            {
                match rx.try_recv() {
                    Ok(Ok(saved_name)) => {
                        tracing::info!(job_id = job.id, account = job.account, "文件下载完成");
                        job.status = JobStatus::Done;
                        job.saved_name = Some(saved_name.clone());
                        job.rx = None;
                        if job.open_after {
                            let path = job.folder.join(&saved_name);
                            open_path_externally(&path);
                        }
                    }
                    Ok(Err(err)) => {
                        tracing::warn!(
                            job_id = job.id,
                            account = job.account,
                            error = %err,
                            "文件下载失败"
                        );
                        job.status = JobStatus::Failed;
                        job.error = Some(err.to_owned());
                        job.rx = None;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => {
                        tracing::warn!(job_id = job.id, account = job.account, "下载线程意外退出");
                        job.status = JobStatus::Failed;
                        job.error = Some("下载线程意外退出".into());
                        job.rx = None;
                    }
                }
            }
        }
        queue::pump_flash(self, &waker);
    }

    pub fn reset(&mut self, account: usize, _removed: bool) {
        // 只丢弃本账号的等待队列，别的账号正在解析的请求不受影响。
        self.resolving.retain(|(owner, _), _| *owner != account);
        for job in &mut self.jobs {
            if job.account == account && job.status == JobStatus::ResolvingUrl {
                job.status = JobStatus::Failed;
                job.error = Some("连接已断开".into());
            }
        }
        if self.video.as_ref().is_some_and(|v| v.account == account) {
            self.video = None;
        }
    }
}
