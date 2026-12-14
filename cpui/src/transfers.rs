//! 文件收发、下载队列、URL 刷新、视频卡片与按会话自动下载（C13, D16, D18, D19）。

pub mod storage;

#[cfg(test)]
#[path = "transfers/tests/mod.rs"]
mod tests;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicU64, mpsc};

use cpui::AppControl;
use serde::{Deserialize, Serialize};

use crate::ica::types::files::MessageFile;

mod queue;
mod rules;
mod video;
mod view;

pub use queue::{on_event, start_download};
pub use rules::{default_download_dir, ensure_rules_loaded, resolve_download_dir};
pub use video::{open_path_externally, open_video};
pub use view::{open_manager, show};

pub type Result<T> = std::result::Result<T, &'static str>;

pub const DIALOG: &str = "ica-transfers-manager";
pub const VIDEO_DIALOG: &str = "ica-video-preview";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobStatus {
    ResolvingUrl,
    Downloading,
    Done,
    Failed,
}

pub struct TransferJob {
    pub id: u64,
    pub account: usize,
    pub file_name: String,
    pub url: Option<String>,
    pub folder: PathBuf,
    pub saved_name: Option<String>,
    pub expected_size: Option<u64>,
    pub progress: Arc<AtomicU64>,
    pub status: JobStatus,
    pub error: Option<String>,
    pub open_after: bool,
    rx: Option<mpsc::Receiver<std::result::Result<String, &'static str>>>,
}

#[derive(Clone)]
pub struct PendingResolve {
    pub job_id: u64,
}

#[derive(Clone)]
pub struct VideoPreview {
    pub account: usize,
    pub room_id: i64,
    pub remote_room: i64,
    pub remote_msg_id: String,
    pub file: MessageFile,
    pub opening: bool,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct RoomDownloadRule {
    pub auto_download: bool,
    pub path: String,
}

#[derive(Default)]
pub struct Transfers {
    open: bool,
    opening: bool,
    next_id: u64,
    pub jobs: Vec<TransferJob>,
    pub resolving: HashMap<String, PendingResolve>,
    pub video: Option<VideoPreview>,
    pub rules: HashMap<(usize, i64), RoomDownloadRule>,
    pub pending_save_as: Option<(usize, i64, MessageFile)>,
    pub pending_room_dir: Option<(usize, i64)>,
    pub rules_loaded: bool,
}

impl Transfers {
    pub fn update(&mut self, app: &mut AppControl<'_>) {
        let mut any_active = false;
        for job in &mut self.jobs {
            if job.status == JobStatus::Downloading
                && let Some(rx) = &job.rx
            {
                match rx.try_recv() {
                    Ok(Ok(saved_name)) => {
                        job.status = JobStatus::Done;
                        job.saved_name = Some(saved_name.clone());
                        job.rx = None;
                        if job.open_after {
                            let path = job.folder.join(&saved_name);
                            open_path_externally(&path);
                        }
                    }
                    Ok(Err(err)) => {
                        job.status = JobStatus::Failed;
                        job.error = Some(err.to_owned());
                        job.rx = None;
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        any_active = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        job.status = JobStatus::Failed;
                        job.error = Some("下载线程意外退出".into());
                        job.rx = None;
                    }
                }
            }
        }
        let _ = (app, any_active);
    }

    pub fn reset(&mut self, account: usize, _removed: bool) {
        self.resolving.clear();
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
