//! 可见的远程图片按需加载，必要时也能只响应点击。任务和缓存归属于原始消息中的
//! 一个图片槽，不依赖当前窗口。
//!
//! `Loader` 只负责有界的网络/解码任务生命周期：并发许可覆盖下载、缓存读取和解码，
//! 完成结果回到 UI 线程后再按消息代际发布。聊天、头像、相册和查看器使用不同的
//! 加载器，避免低优先级的预览或磁盘 I/O 阻塞普通聊天图片。

mod archive;
pub mod avatars;
mod cache;
pub mod cache_overview;
pub mod gallery;
pub mod large_preview;
pub mod motion;
mod nt;
pub mod original_save;
mod public_image;
#[cfg(test)]
mod tests;
mod thumbnails;
pub mod transfers;
pub mod viewer;
pub mod visual;
#[cfg(not(target_env = "ohos"))]
pub mod voice;

/// OpenHarmony 当前先复用消息/会话渲染，不启用桌面音频设备；保留相同的语音
/// 数据接口，让聊天卡片和工具栏无需分叉，设备音频能力接入后只需替换本模块。
#[cfg(target_env = "ohos")]
pub mod voice {
    use std::sync::Arc;
    use std::time::Duration;

    use crate::ica::{BridgeEvent, types::files::MessageFile};
    use crate::model::Chat;
    use cpui::Ui;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum PlayStage {
        Loading,
        Playing,
        Paused,
        Finished,
        Failed,
    }

    #[derive(Clone, PartialEq, Eq, Debug)]
    pub enum PlayTarget {
        Preview,
        Message(usize, i64, u64, usize),
    }

    pub struct Playback {
        pub target: PlayTarget,
        pub stage: PlayStage,
        pub duration: Duration,
        pub error: Option<String>,
    }

    pub struct Tile {
        pub stage: Option<PlayStage>,
        pub duration: Option<Duration>,
        pub position: Duration,
        pub error: Option<String>,
    }

    pub fn is_audio(file: &MessageFile) -> bool {
        let mime = file.file_type.to_ascii_lowercase();
        mime.starts_with("audio/") || matches!(mime.as_str(), "record" | "audio")
    }

    pub fn clock(duration: Duration, round_up: bool) -> String {
        let seconds = duration.as_secs() + u64::from(round_up && duration.subsec_nanos() != 0);
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum RecordStage {
        Idle,
        Recording,
        Stopping,
        Ready,
        Sending,
    }

    pub struct Recorder {
        pub open: bool,
        pub account: usize,
        pub room_id: i64,
        pub stage: RecordStage,
        pub duration: Duration,
        pub wav: Option<Arc<[u8]>>,
        pub request_id: Option<u64>,
        pub error: Option<String>,
    }

    impl Recorder {
        pub fn holds(&self) -> bool {
            self.wav.is_some() || self.stage != RecordStage::Idle || self.request_id.is_some()
        }
    }

    impl Default for Recorder {
        fn default() -> Self {
            Self {
                open: false,
                account: 0,
                room_id: 0,
                stage: RecordStage::Idle,
                duration: Duration::ZERO,
                wav: None,
                request_id: None,
                error: None,
            }
        }
    }

    pub struct Voice {
        pub volume: u8,
        pub recorder: Recorder,
        pub playback: Option<Playback>,
    }

    impl Default for Voice {
        fn default() -> Self {
            Self {
                volume: 100,
                recorder: Recorder::default(),
                playback: None,
            }
        }
    }

    impl Voice {
        pub fn tile(
            &mut self,
            _ui: &Ui<'_>,
            target: PlayTarget,
            _url: &str,
            _bridge: Option<&str>,
        ) -> Tile {
            let playback = self.playback.as_ref().filter(|item| item.target == target);
            Tile {
                stage: playback.map(|item| item.stage),
                duration: playback.map(|item| item.duration),
                position: Duration::ZERO,
                error: playback.and_then(|item| item.error.clone()),
            }
        }
        pub fn poll_tasks(&mut self) {}
        pub fn reset(&mut self, _account: usize, _removed: bool) {
            self.close_recorder();
            self.playback = None;
        }
        pub fn close_recorder(&mut self) {
            self.recorder = Recorder::default();
        }
        pub fn stop_preview(&mut self) {
            self.playback = None;
        }
        pub fn stop_playback(&mut self) {
            self.playback = None;
        }
    }

    pub fn open_recorder(_chat: &mut Chat, _index: usize) -> Result<(), &'static str> {
        Err("OpenHarmony 暂不支持录音")
    }
    pub fn recorded_room(_chat: &Chat) -> Result<usize, &'static str> {
        Err("OpenHarmony 暂不支持录音")
    }
    pub fn send_recording(_chat: &mut Chat) -> Result<(), &'static str> {
        Err("OpenHarmony 暂不支持录音")
    }
    pub fn toggle_message_voice(
        _ui: &mut Ui<'_>,
        _chat: &mut Chat,
        _index: usize,
        _id: u64,
        _slot: usize,
        _url: &str,
    ) {
    }
    pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}
    pub fn maintain(_chat: &mut Chat) {}
    pub fn show_composer(_ui: &mut Ui<'_>, _chat: &mut Chat, _index: usize) {}
}

use crate::ica::BridgeHandle;
use crate::model::{Picture, PictureLoadStage, Room};
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    runtime::Runtime,
    sync::{Semaphore, mpsc, oneshot},
    task::AbortHandle,
};

pub use cache::{demo as demo_cache, set_retention as set_cache_retention};
pub use nt::{Remote, Stamp, download as download_image, roaming_preview_url};
pub use thumbnails::Thumbnails;

const MAX_PENDING: usize = 3;
const CHAT_IMAGE_DEFAULT_CONCURRENCY: usize = 5;
const CACHE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_IMAGES: usize = 256;
const CHAT_CACHE_BYTES: usize = 200 * 1024 * 1024;
const THUMBNAIL_CACHE_BYTES: usize = 64 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(35);
// 命中缓存上限而释放的图片。留着这条标记，自动加载就不会立即把它再下回来。
const EVICTED: &str = "图片已移出缓存";
pub const BUSY: &str = "图片加载繁忙，请稍后重试";
pub const REPEAT_SEND_LIMIT: &str = "原图超过图片发送上限，未发送 +1";
pub const REPEAT_DOWNLOAD_LIMIT: &str = "原图超过已应用的下载上限，未发送 +1";
/// 自动和手工预览都不把超过此预算的原始响应读入内存。
pub const CHAT_IMAGE_BUFFER_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatImageLimit {
    Configured(u64),
    /// 压缩后的文件超过普通预览的响应缓冲上限。
    PreviewMemory,
    /// 文件已通过下载字节上限，但像素尺寸或解码内存超过普通预览预算。
    DecodeBudget,
    LocalPreview,
    OriginalNotPreviewable,
    ArchivedOriginal,
}

impl ChatImageLimit {
    pub fn blocks(self, current: u64) -> bool {
        match self {
            Self::Configured(previous) => current <= previous,
            Self::PreviewMemory
            | Self::DecodeBudget
            | Self::LocalPreview
            | Self::OriginalNotPreviewable
            | Self::ArchivedOriginal => true,
        }
    }

    pub fn message(self, ui: &cpui::Ui<'_>) -> &'static str {
        let tr = crate::app::i18n::text(ui);
        match self {
            Self::Configured(_) => tr.chat_image_download_limit,
            Self::PreviewMemory => tr.chat_image_preview_limit,
            Self::DecodeBudget => tr.chat_image_decode_budget,
            Self::LocalPreview => tr.chat_local_large_preview,
            Self::OriginalNotPreviewable => tr.chat_disk_only_original,
            Self::ArchivedOriginal => tr.chat_copy_cached_original,
        }
    }

    pub fn repeat_rejection(self, download_limit: u64) -> Option<&'static str> {
        match self {
            Self::Configured(previous)
                if download_limit.min(crate::model::MAX_IMAGE_BYTES as u64) <= previous =>
            {
                Some(if download_limit <= previous {
                    REPEAT_DOWNLOAD_LIMIT
                } else {
                    REPEAT_SEND_LIMIT
                })
            }
            Self::Configured(_) => None,
            Self::PreviewMemory => Some(REPEAT_SEND_LIMIT),
            Self::DecodeBudget => Some("原图超过解码预算，未发送 +1"),
            Self::LocalPreview | Self::ArchivedOriginal | Self::OriginalNotPreviewable => {
                Some("原图仅可另存，未发送 +1")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    Legacy(&'static str),
    DownloadFailed,
    ExpiredImageKey,
    Unavailable,
    RefreshFailed,
    RefreshTimeout,
    RefreshedUnavailable,
    ArchiveFailed,
    Limit(ChatImageLimit),
    SizedLimit(ChatImageLimit, u64),
}

impl LoadError {
    pub fn message(self) -> Option<&'static str> {
        Some(match self {
            Self::Legacy(message) => message,
            Self::DownloadFailed => "图片下载失败",
            Self::ExpiredImageKey => "图片链接已过期",
            Self::Unavailable => "图片不可用",
            Self::RefreshFailed => "图片地址刷新失败",
            Self::RefreshTimeout => "图片地址刷新超时",
            Self::RefreshedUnavailable => "图片仍不可用",
            Self::ArchiveFailed => "大图原图未能写入缓存，可以重试或另存原图",
            Self::Limit(_) | Self::SizedLimit(_, _) => return None,
        })
    }
}

impl From<&'static str> for LoadError {
    fn from(error: &'static str) -> Self {
        Self::Legacy(error)
    }
}

#[derive(Clone, Copy)]
pub struct LoadScope {
    pub owner: Option<i64>,
    pub policy: LoadPolicy,
    pub manual_file_refresh: bool,
}

#[derive(Clone, Copy)]
pub enum LoadPolicy {
    Legacy,
    Chat { limit: u64, archive: bool },
    Repeat { limit: u64 },
    ForcePreview,
}

impl LoadPolicy {
    fn archive_limit(self) -> Option<u64> {
        match self {
            Self::Chat {
                limit,
                archive: true,
            } => Some(limit),
            Self::ForcePreview => Some(large_preview::MAX_BYTES),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quality {
    Preview,
    Original,
}

pub struct Request {
    pub message: u64,
    pub index: usize,
    pub quality: Quality,
}

pub type Loaded = Result<LoadedImage, LoadError>;

pub enum LoadedImage {
    Inline(Arc<[u8]>, Quality),
    Archived {
        original_size: u64,
        preview: Option<Arc<[u8]>>,
        staged: Option<ArchiveReady>,
    },
}

pub struct ArchiveReady {
    pub key: String,
    pub uid: i64,
    pub manual: bool,
    pub staged: original_save::stream::Staged,
    // Temp 同样占用自动落盘名额，直到 UI 核对账号和代际。
    pub guard: archive::Guard,
}

#[derive(Clone)]
struct Target {
    account: usize,
    room: i64,
    remote_room: i64,
    message: u64,
    index: usize,
    stamp: nt::Stamp,
}

fn picture(room: &mut Room, message: u64, index: usize) -> Option<&mut Picture> {
    room.messages
        .iter_mut()
        .find(|m| m.id == message && !m.system && !m.hidden)?
        .images
        .get_mut(index)
}

impl Target {
    fn same_slot(&self, other: &Self) -> bool {
        self.account == other.account
            && self.room == other.room
            && self.remote_room == other.remote_room
            && self.message == other.message
            && self.index == other.index
    }

    fn find<'a>(&self, rooms: &'a mut [Room]) -> Option<&'a mut Picture> {
        let room = rooms.iter_mut().find(|r| {
            r.account == self.account && r.id == self.room && r.remote_id == self.remote_room
        })?;
        let pic = picture(room, self.message, self.index)?;
        // 同 ID 的编辑或重新下发即使 URL 相同，也不能接收上一代任务的结果。
        self.stamp.matches(pic.remote.as_ref()?).then_some(pic)
    }
}

struct Pending {
    target: Target,
    result: oneshot::Receiver<Loaded>,
    decode: mpsc::UnboundedReceiver<()>,
    abort: AbortHandle,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

pub struct Loader {
    // 离线回归只挂起本次模拟传输，仍经过与实际请求相同的超时、唤醒和回收逻辑。
    #[cfg(test)]
    stalled_timeout: Option<Duration>,
    pending: Vec<Pending>,
    archives: Vec<(Target, ArchiveReady)>,
    slots: Arc<Semaphore>,
    // 编码数据只放在消息中；记录淘汰顺序与计费长度，不为已撤回图片续命。
    cached: VecDeque<(Target, usize)>,
    max_bytes: usize,
    max_images: usize,
    /// 当前 Loader 允许的并发任务数；普通聊天可动态调整，其他窗口保持默认值。
    /// 除信号量外，[`Self::request_with_scope`] 还用该值约束已登记但尚未轮询的 `pending` 任务。
    limit: usize,
}

impl Default for Loader {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            stalled_timeout: None,
            pending: Vec::new(),
            archives: Vec::new(),
            slots: Arc::new(Semaphore::new(MAX_PENDING)),
            cached: VecDeque::new(),
            max_bytes: CACHE_BYTES,
            max_images: CACHE_IMAGES,
            limit: MAX_PENDING,
        }
    }
}

impl Loader {
    pub fn chat() -> Self {
        Self {
            slots: Arc::new(Semaphore::new(CHAT_IMAGE_DEFAULT_CONCURRENCY)),
            max_bytes: CHAT_CACHE_BYTES - THUMBNAIL_CACHE_BYTES,
            max_images: 512,
            limit: CHAT_IMAGE_DEFAULT_CONCURRENCY,
            ..Self::default()
        }
    }

    /// 调整普通聊天图片的并发上限。正在下载的任务不被打断，新任务改从按新上限创建的信号量取许可，
    /// 避免在途任务完成后的旧许可重新抬高上限。自动加载与手动点击
    /// 共享同一安全边界；闪传、转发和查看器各自持有独立 Loader。
    pub fn set_chat_concurrency(&mut self, concurrency: i64) {
        let target = concurrency.clamp(1, 20) as usize;
        if target != self.limit {
            // 在途任务持有的是旧信号量的 OwnedSemaphorePermit，替换 self.slots 不会取消它们，
            // 也不会让它们在结束时回报到新许可池。新任务从按新上限创建的信号量取许可，
            // 因此无论旧任务何时结束、是否已被取消，后续并发都稳定受 target 约束。
            // 这里不能对旧信号量 add/forget_permits：forget_permits 只能收回空闲许可，无法
            // 抵消旧任务完成后释放的许可，缩容后实际许可总量会大于新上限。
            self.slots = Arc::new(Semaphore::new(target));
            self.limit = target;
        }
    }

    pub fn request(
        &mut self,
        runtime: &Runtime,
        handle: BridgeHandle,
        owner: Option<i64>,
        wake: Arc<dyn Fn() + Send + Sync>,
        room: &mut Room,
        request: Request,
    ) -> Result<(), &'static str> {
        self.request_with_scope(
            runtime,
            handle,
            LoadScope {
                owner,
                policy: LoadPolicy::Legacy,
                manual_file_refresh: false,
            },
            wake,
            room,
            request,
        )
    }

    pub fn request_with_scope(
        &mut self,
        runtime: &Runtime,
        handle: BridgeHandle,
        scope: LoadScope,
        wake: Arc<dyn Fn() + Send + Sync>,
        room: &mut Room,
        request: Request,
    ) -> Result<(), &'static str> {
        let Request {
            message: message_id,
            index,
            quality,
        } = request;
        let (account, id, remote_room) = (room.account, room.id, room.remote_id);
        if handle.bridge_key() != account.to_string() {
            return Err("图片来源账号不匹配");
        }
        let file_message = (scope.manual_file_refresh && scope.owner.is_some())
            .then(|| file_refresh_message(room, message_id, index))
            .flatten();
        let pic = picture(room, message_id, index).ok_or("消息图片已失效")?;
        if matches!(scope.policy, LoadPolicy::ForcePreview) && !original_save::eligible(pic) {
            return Err("当前图片不支持强制预览");
        }
        let scope = if (pic.sticker || pic.gif) && matches!(scope.policy, LoadPolicy::Chat { .. }) {
            LoadScope {
                policy: LoadPolicy::Legacy,
                ..scope
            }
        } else {
            scope
        };
        // GIF/表情必须取原图，覆盖在“已有预览就跳过”之前；单帧 GIF 预览被识别升级后仍要能继续拉原图。
        let quality = if pic.sticker || pic.gif {
            Quality::Original
        } else {
            quality
        };
        if let Some(failure) = pic.image_limit {
            match scope.policy {
                LoadPolicy::Chat { limit, .. } if failure.blocks(limit) => return Ok(()),
                LoadPolicy::Repeat { limit } => {
                    if let Some(reason) = failure.repeat_rejection(limit) {
                        return Err(reason);
                    }
                }
                _ => {}
            }
        }
        if pic.loading
            || pic.bytes.is_some()
            || (quality == Quality::Preview && pic.preview.is_some())
        {
            return Ok(());
        }
        let remote = pic.remote.clone().ok_or("不支持此图片来源")?;
        // 完成但尚未轮询的字节同样占用名额；取消后仍在解码的工作持有许可。
        if self.pending.len() >= self.limit {
            return Err(BUSY);
        }
        let slot = self.slots.clone().try_acquire_owned().map_err(|_| BUSY)?;
        pic.loading = true;
        pic.load_stage = PictureLoadStage::Downloading;
        pic.error = None;
        pic.image_limit = None;
        let target = Target {
            account,
            room: id,
            remote_room,
            message: message_id,
            index,
            stamp: remote.stamp(),
        };
        let (tx, result) = oneshot::channel();
        let (decode_tx, decode) = mpsc::unbounded_channel();
        #[cfg(test)]
        let stalled = self.stalled_timeout;
        tracing::debug!(account, room = id, message = message_id, index, quality = ?quality, "图片任务已提交");
        let job = runtime.spawn(async move {
            let started = Instant::now();
            let decode_wake = Arc::clone(&wake);
            let on_decode = Arc::new(move || {
                tracing::debug!(
                    account,
                    room = id,
                    message = message_id,
                    index,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "图片进入解码阶段"
                );
                let _ = decode_tx.send(());
                decode_wake();
            });
            let transfer = remote.load(nt::LoadRequest {
                handle,
                slot,
                quality,
                scope,
                room: remote_room,
                message: message_id,
                file_message,
                on_decode,
            });
            let deadline = if scope.policy.archive_limit().is_some() && scope.owner.is_some() {
                Duration::from_secs(180)
            } else {
                TIMEOUT
            };
            #[cfg(test)]
            let (deadline, transfer) = (stalled.unwrap_or(deadline), async move {
                if stalled.is_some() {
                    std::future::pending::<()>().await;
                }
                transfer.await
            });
            let outcome = tokio::time::timeout(deadline, transfer)
                .await
                .unwrap_or(Err("图片加载超时".into()));
            tracing::debug!(
                account,
                room = id,
                message = message_id,
                index,
                elapsed_ms = started.elapsed().as_millis() as u64,
                success = outcome.is_ok(),
                "图片任务结束"
            );
            if tx.send(outcome).is_ok() {
                wake();
            }
        });
        self.pending.push(Pending {
            target,
            result,
            decode,
            abort: job.abort_handle(),
        });
        Ok(())
    }

    pub fn poll(&mut self, rooms: &mut [Room]) -> bool {
        let mut changed = false;
        self.pending.retain_mut(|job| {
            let Some(pic) = job.target.find(rooms).filter(|p| p.loading) else {
                return false;
            };
            if job.decode.try_recv().is_ok() {
                pic.load_stage = PictureLoadStage::Decoding;
                changed = true;
            }
            let outcome = match job.result.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) => return true,
                Err(oneshot::error::TryRecvError::Closed) => Err("图片任务中断".into()),
            };
            pic.loading = false;
            pic.load_stage = PictureLoadStage::Idle;
            match outcome {
                Ok(LoadedImage::Inline(bytes, quality)) => {
                    // 原图替换预览，只计费一次；旧队列项不可在稍后淘汰新图。
                    self.cached
                        .retain(|(target, _)| !target.same_slot(&job.target));
                    self.cached.push_back((job.target.clone(), bytes.len()));
                    match quality {
                        Quality::Preview => {
                            // Bridge 的普通图片类型常统一标成 image/jpeg；QQ 的 720 规格预览会把 GIF
                            // 压成单帧 GIF。看到 GIF 头就标记动图，下一帧自动升级请求原图播放。
                            if bytes.starts_with(b"GIF8") {
                                pic.gif = true;
                            }
                            pic.preview = Some(bytes);
                        }
                        Quality::Original => {
                            pic.original_size = Some(bytes.len() as u64);
                            pic.preview = None;
                            pic.bytes = Some(bytes);
                        }
                    }
                }
                Ok(LoadedImage::Archived {
                    original_size,
                    preview,
                    staged,
                }) => {
                    pic.original_size = Some(original_size);
                    let found_cached = staged.is_none();
                    if let Some(staged) = staged {
                        self.archives.push((job.target.clone(), staged));
                    }
                    if pic.preview.is_none()
                        && let Some(preview) = preview
                    {
                        self.cached
                            .retain(|(target, _)| !target.same_slot(&job.target));
                        self.cached.push_back((job.target.clone(), preview.len()));
                        pic.preview = Some(preview);
                        pic.image_limit = Some(ChatImageLimit::LocalPreview);
                    } else {
                        pic.image_limit = Some(if found_cached {
                            ChatImageLimit::ArchivedOriginal
                        } else {
                            ChatImageLimit::OriginalNotPreviewable
                        });
                    }
                }
                Err(LoadError::Limit(limit)) => pic.image_limit = Some(limit),
                Err(LoadError::SizedLimit(limit, bytes)) => {
                    pic.original_size = Some(bytes);
                    pic.image_limit = Some(limit);
                }
                Err(error) => pic.error = error.message(),
            }
            changed = true;
            false
        });
        if changed {
            self.evict(rooms);
        }
        changed
    }

    fn evict(&mut self, rooms: &mut [Room]) {
        self.cached.retain(|(target, _)| !target.stamp.expired());
        let mut total: usize = self.cached.iter().map(|(_, size)| size).sum();
        while self.cached.len() > self.max_images || total > self.max_bytes {
            let Some((target, size)) = self.cached.pop_front() else {
                break;
            };
            total -= size;
            if let Some(pic) = target.find(rooms) {
                pic.bytes = None;
                pic.preview = None;
                // 命中上限时必须释放，哪怕是正在看的图片。标记后自动加载不再重试，
                // 由用户点按重新加载，避免"淘汰 → 立即再请求"的循环。
                pic.error = Some(EVICTED);
                pic.image_limit = None;
            }
        }
    }

    pub fn publish_archives(
        &mut self,
        rooms: &mut [Room],
        reading: ica_config::cpui::Reading,
        uid: impl Fn(usize) -> Option<i64>,
    ) -> bool {
        let mut changed = false;
        for (target, ready) in self.archives.drain(..) {
            if uid(target.account) != Some(ready.uid) {
                tracing::debug!(stage = "发布", reason = "账号已变更", "已取消缓存大图原图");
                continue;
            }
            let Some(pic) = target.find(rooms) else {
                tracing::debug!(
                    stage = "发布",
                    reason = "原图片已变更",
                    "已取消缓存大图原图"
                );
                continue;
            };
            if !ready.manual && !reading.archive_large_chat_images {
                // 缩略图仍可用，但原图没有发布，不能让查看器以为缓存里已有原图。
                if pic.image_limit == Some(ChatImageLimit::LocalPreview) {
                    pic.image_limit = None;
                    changed = true;
                }
                tracing::debug!(
                    stage = "发布",
                    reason = "自动归档已关闭",
                    "已取消缓存大图原图"
                );
                continue;
            }
            let limit = if ready.manual {
                large_preview::MAX_BYTES
            } else {
                reading.chat_image_limit_bytes()
            };
            if ready.staged.bytes > limit {
                tracing::debug!(
                    stage = "发布",
                    bytes = ready.staged.bytes,
                    limit,
                    "大图原图超过当前下载上限，未写缓存"
                );
                pic.image_limit = Some(ChatImageLimit::Configured(limit));
                changed = true;
                continue;
            }
            let bytes = ready.staged.bytes;
            match archive::publish(ready.staged, &ready.key, &ready.guard) {
                Ok(()) if pic.image_limit == Some(ChatImageLimit::OriginalNotPreviewable) => {
                    pic.image_limit = Some(ChatImageLimit::ArchivedOriginal);
                    changed = true;
                }
                Ok(()) => {}
                Err(_) => {
                    tracing::warn!(
                        stage = "发布",
                        reason = "无法原子写入缓存",
                        bytes,
                        "大图原图缓存失败"
                    );
                    pic.image_limit = None;
                    pic.error = LoadError::ArchiveFailed.message();
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn cancel(&mut self, account: usize, rooms: &mut [Room]) {
        self.archives
            .retain(|(target, _)| target.account != account);
        self.pending.retain(|job| job.target.account != account);
        self.cached.retain(|(key, _)| key.account != account);
        for room in rooms.iter_mut().filter(|r| r.account == account) {
            for msg in &mut room.messages {
                for pic in &mut msg.images {
                    if pic.remote.is_some() {
                        pic.loading = false;
                        pic.load_stage = PictureLoadStage::Idle;
                        pic.bytes = None;
                        pic.preview = None;
                        pic.error = None;
                        pic.image_limit = None;
                    }
                }
            }
        }
    }

    /// 进程退出时主动取消所有图片任务；运行时随后用短超时关闭，避免等待慢网络。
    pub fn abort_all(&mut self) {
        self.pending.clear();
        self.archives.clear();
    }
}

fn file_refresh_message(room: &Room, id: u64, index: usize) -> Option<String> {
    // Bridge 的接口只返回一个文件地址且不接受槽位。只在原消息恰有一个图附件时使用。
    let message = room.messages.iter().find(|message| message.id == id)?;
    if index != 0
        || message.images.len() != 1
        || message.reply_files.len() != 1
        || !message.downloads.is_empty()
        || message.file.is_some()
        || message.remote_id.is_empty()
        || message.hidden
        || message.system
        || message.visibility.deleted
        || message.visibility.hide
        || message.visibility.flash
        || !message.images[0]
            .remote
            .as_ref()
            .is_some_and(Remote::is_ftn_signed_file)
    {
        return None;
    }
    Some(message.remote_id.clone())
}

/// 重进会话时允许可见图片从二级缓存恢复；不在同一帧反复补刚淘汰的图片。
pub fn reopen(room: &mut Room) {
    for picture in room
        .messages
        .iter_mut()
        .flat_map(|message| &mut message.images)
    {
        if matches!(picture.error, Some(EVICTED | REPEAT_SEND_LIMIT)) && picture.external.is_none()
        {
            picture.error = None;
        }
    }
}
