//! 仅连接模式为已确认账号的可见用户和群按数字身份请求官方头像。
//! 占位、失败和未启用都返回 None；关闭立即丢弃所有正在下载和已缓存的数据。
//! 头像请求与解码使用专用运行时，不进入 Bridge 的普通图片工作队列。

#[cfg(test)]
#[path = "tests/avatars.rs"]
mod tests;

use crate::{app::demo, bridge::Bridge, media::viewer::bounded_decode};
use cpui::Bitmap;
use image::RgbaImage;
use reqwest::{Client, StatusCode};
use std::{
    cell::RefCell,
    collections::VecDeque,
    future::Future,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    runtime::Runtime,
    sync::{Semaphore, oneshot},
    task::{AbortHandle, JoinError},
};

pub fn lookup(bridge: Option<&Bridge>, account: usize, id: i64, group: bool) -> Option<Bitmap> {
    match bridge {
        Some(bridge) => bridge.avatar(account, id, group),
        None if account == 0 => demo::avatar(id, group),
        None => None,
    }
}

/// 已有会话须校验本地键与远端身份的绑定，通讯录则可以没有会话。
pub fn for_room(
    bridge: Option<&Bridge>,
    prefs: &crate::preferences::Preferences,
    room: &crate::model::Room,
    sender: Option<i64>,
) -> Option<Bitmap> {
    if prefs.hide_avatars || bridge.is_some_and(|b| !b.can_dispatch(room)) {
        return None;
    }
    match sender {
        Some(id) if id > 0 => lookup(bridge, room.account, id, false),
        Some(_) => None,
        None => lookup(bridge, room.account, room.remote_id, room.group),
    }
}

const MAX_ACTIVE: usize = 3;
/// 资料头像原图和缩略头像各自保留阻塞解码名额。
pub const FULL_SIZE_ACTIVE: usize = 1;
const MAX_CACHE: usize = 192;
const MAX_BYTES: usize = 1024 * 1024;
const RETRY_AFTER: Duration = Duration::from_secs(120);

/// 构造官方 CDN 地址；账号和会话身份校验由调用入口负责。
pub fn cdn_address(id: u64, group: bool, original: bool) -> String {
    if group {
        let size = if original { "0/" } else { "100" };
        format!("https://p.qlogo.cn/gh/{id}/{id}/{size}")
    } else {
        let size = if original { 0 } else { 140 };
        format!("https://q1.qlogo.cn/g?b=qq&nk={id}&s={size}")
    }
}

/// 只在实际请求头像时启动。与连接、聊天图片和公告配图完全分开。
pub fn runtime() -> Option<&'static Runtime> {
    static AVATARS: OnceLock<Option<Runtime>> = OnceLock::new();
    AVATARS
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .thread_name("ica-avatars")
                .worker_threads(1)
                .max_blocking_threads(MAX_ACTIVE + FULL_SIZE_ACTIVE)
                .enable_all()
                .build()
                .inspect_err(|error| tracing::warn!(%error, "无法启动头像加载线程"))
                .ok()
        })
        .as_ref()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    account: usize,
    id: i64,
}

impl Key {
    fn new(account: usize, id: i64, group: bool) -> Option<Self> {
        // Bridge 的群号是负数。绝不能把本地会话键或负的发言人标识当成头像地址。
        (id != 0 && id != i64::MIN && group == (id < 0)).then_some(Self { account, id })
    }

    fn address(self) -> String {
        cdn_address(self.id.unsigned_abs(), self.id < 0, false)
    }
}

struct Pending {
    key: Key,
    abort: AbortHandle,
    result: oneshot::Receiver<Option<RgbaImage>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

enum Entry {
    Ready(Bitmap),
    Failed(Instant),
}

#[derive(Default)]
struct Cache {
    client: Arc<OnceLock<Option<Client>>>,
    pending: Vec<Pending>,
    entries: VecDeque<(Key, Entry)>,
}

impl Cache {
    fn collect(&mut self, now: Instant) {
        self.pending.retain_mut(|job| {
            let image = match job.result.try_recv() {
                Ok(img) => img,
                Err(oneshot::error::TryRecvError::Empty) => return true,
                Err(oneshot::error::TryRecvError::Closed) => None,
            };
            let entry = image
                .and_then(|img| Bitmap::from_rgba(img.width(), img.height(), img.into_raw()))
                .map_or(Entry::Failed(now + RETRY_AFTER), Entry::Ready);
            if self.entries.len() == MAX_CACHE {
                self.entries.pop_front();
            }
            self.entries.push_back((job.key, entry));
            false
        });
    }
}

pub struct Avatars(RefCell<Option<Cache>>);

impl Default for Avatars {
    fn default() -> Self {
        Self(RefCell::new(Some(Cache::default())))
    }
}

impl Avatars {
    pub fn enabled(&self) -> bool {
        self.0.borrow().is_some()
    }

    pub fn set_enabled(&self, enabled: bool) {
        if enabled != self.enabled() {
            *self.0.borrow_mut() = enabled.then(Cache::default);
        }
    }

    pub fn cancel(&self, account: usize) {
        if let Some(cache) = self.0.borrow_mut().as_mut() {
            cache.pending.retain(|job| job.key.account != account);
            cache.entries.retain(|(key, _)| key.account != account);
        }
    }

    pub fn get(
        &self,
        wake: Arc<dyn Fn() + Send + Sync>,
        account: usize,
        id: i64,
        group: bool,
    ) -> Option<Bitmap> {
        self.get_with(
            Key::new(account, id, group)?,
            wake,
            |client, key| async move { fetch(&client, key).await },
        )
    }

    fn get_with<F>(
        &self,
        key: Key,
        wake: Arc<dyn Fn() + Send + Sync>,
        load: impl FnOnce(Arc<OnceLock<Option<Client>>>, Key) -> F,
    ) -> Option<Bitmap>
    where
        F: Future<Output = Option<RgbaImage>> + Send + 'static,
    {
        let mut state = self.0.borrow_mut();
        let cache = state.as_mut()?;
        let now = Instant::now();
        cache.collect(now);
        if let Some(i) = cache.entries.iter().position(|(id, _)| *id == key) {
            let (_, entry) = cache.entries.remove(i)?;
            if !matches!(entry,Entry::Failed(until) if now>=until) {
                let bitmap = match &entry {
                    Entry::Ready(b) => Some(b.clone()),
                    Entry::Failed(_) => None,
                };
                cache.entries.push_back((key, entry));
                return bitmap;
            }
        }
        // 不为屏外项目排队：名额释放时唤醒，下一帧仍然可见才申请。
        if cache.pending.len() >= MAX_ACTIVE || cache.pending.iter().any(|job| job.key == key) {
            return None;
        }
        let runtime = runtime()?;
        let load = load(Arc::clone(&cache.client), key);
        let (tx, result) = oneshot::channel();
        let task = runtime.spawn(async move {
            let outcome = tokio::time::timeout(Duration::from_secs(9), load)
                .await
                .ok()
                .flatten();
            if tx.send(outcome).is_ok() {
                wake();
            }
        });
        cache.pending.push(Pending {
            key,
            result,
            abort: task.abort_handle(),
        });
        None
    }
}

async fn fetch(client: &OnceLock<Option<Client>>, key: Key) -> Option<RgbaImage> {
    if cfg!(test) {
        return None;
    }
    let kind = if key.id < 0 { "group" } else { "user" };
    let host = if key.id < 0 {
        "p.qlogo.cn"
    } else {
        "q1.qlogo.cn"
    };
    let client = client
        .get_or_init(|| {
            match Client::builder()
                .https_only(true)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(8))
                .build()
            {
                Ok(client) => Some(client),
                Err(error) => {
                    tracing::error!(
                        account = key.account,
                        host,
                        error = %crate::app::logging::request_error(error),
                        "头像 HTTP 客户端初始化失败"
                    );
                    None
                }
            }
        })
        .as_ref()?;
    let mut response = match client.get(key.address()).send().await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(
                account = key.account,
                kind,
                host,
                error = %crate::app::logging::request_error(error),
                "头像下载请求失败"
            );
            return None;
        }
    };
    let status = response.status();
    if status != StatusCode::OK {
        tracing::warn!(
            account = key.account,
            kind,
            host,
            status = status.as_u16(),
            "头像下载返回异常状态"
        );
        return None;
    }
    if let Some(length) = response.content_length()
        && length > MAX_BYTES as u64
    {
        tracing::warn!(
            account = key.account,
            kind,
            host,
            bytes = length,
            limit = MAX_BYTES,
            "头像响应超过大小限制"
        );
        return None;
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if chunk.len() > MAX_BYTES - bytes.len() {
                    tracing::warn!(
                        account = key.account,
                        kind,
                        host,
                        bytes = bytes.len(),
                        limit = MAX_BYTES,
                        "头像下载数据超过大小限制"
                    );
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(
                    account = key.account,
                    kind,
                    host,
                    bytes = bytes.len(),
                    error = %crate::app::logging::request_error(error),
                    "头像下载中断"
                );
                return None;
            }
        }
    }
    let bytes_len = bytes.len();
    match decode_thumbnail(bytes).await {
        Ok(Some(image)) => {
            tracing::debug!(
                account = key.account,
                kind,
                host,
                bytes = bytes_len,
                "头像加载成功"
            );
            Some(image)
        }
        Ok(None) => {
            tracing::warn!(
                account = key.account,
                kind,
                host,
                bytes = bytes_len,
                "头像图片解码失败"
            );
            None
        }
        Err(error) => {
            tracing::warn!(
                account = key.account,
                kind,
                host,
                error = %error,
                "头像解码任务失败"
            );
            None
        }
    }
}

async fn decode_thumbnail(bytes: Vec<u8>) -> Result<Option<RgbaImage>, JoinError> {
    static THUMBNAILS: Semaphore = Semaphore::const_new(MAX_ACTIVE);
    let permit = THUMBNAILS.acquire().await.expect("头像解码名额不会关闭");
    // 取消外层请求也不提前归还仍在运行的解码名额。
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        thumbnail(&bytes)
    })
    .await
}

fn thumbnail(bytes: &[u8]) -> Option<RgbaImage> {
    let image = bounded_decode(bytes, 1024, 1024 * 1024)?;
    Some(image.thumbnail(96, 96).into_rgba8())
}
