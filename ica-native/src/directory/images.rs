//! 资料页只加载内置样片或按数字身份/公告图片 ID 构造的 HTTPS CDN 地址。
//! 头像原图和公告配图各自使用独立运行时、连接池和并发名额。
use std::{sync::OnceLock, time::Duration};

use cpui::Waker;
use reqwest::{Client, Url};
use tokio::{
    runtime::Runtime,
    sync::{Semaphore, oneshot},
    task::AbortHandle,
};

use super::{avatar_url, group_gin};
use crate::media::avatars;

const CDN_HOST: &str = "gdynamic.qpic.cn";
const FAILED: &str = "图片加载失败或格式不受支持";
static AVATAR_ORIGINAL_CLIENT: OnceLock<Option<Client>> = OnceLock::new();
static AVATAR_ORIGINAL_ACTIVE: Semaphore = Semaphore::const_new(avatars::FULL_SIZE_ACTIVE);
static ANNOUNCEMENT_CLIENT: OnceLock<Option<Client>> = OnceLock::new();
static ANNOUNCEMENT_ACTIVE: Semaphore = Semaphore::const_new(4);

pub fn avatar(remote: i64, group: bool) -> Option<Url> {
    if (group && group_gin(remote).is_some()) || (!group && remote > 0) {
        return Url::parse(&avatar_url(remote, group)).ok();
    }
    None
}

pub fn announcement(
    picture: &crate::ica::types::announcement::GroupAnnouncementImage,
) -> Option<Url> {
    let id = &picture.id;
    if id.is_empty()
        || id.len() > 256
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return None;
    }
    let url = Url::parse(&picture.thumbnail_url()).ok()?;
    (url.host_str() == Some(CDN_HOST)).then_some(url)
}

pub struct Job<T> {
    receiver: oneshot::Receiver<Result<T, &'static str>>,
    abort: AbortHandle,
}

impl<T> Job<T> {
    pub fn poll(&mut self) -> Option<Result<T, &'static str>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(oneshot::error::TryRecvError::Empty) => None,
            Err(oneshot::error::TryRecvError::Closed) => Some(Err(FAILED)),
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

pub fn load<T: Send + 'static>(
    url: Url,
    wake: Waker,
    convert: impl FnOnce(Vec<u8>) -> Result<T, &'static str> + Send + 'static,
) -> Result<Job<T>, &'static str> {
    // 不让任何自由文本 URL、带鉴权 URL 或重定向落入通用下载器。
    if cfg!(test)
        || url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(FAILED);
    }
    let (runtime, client, active) = match url.host_str() {
        Some("q1.qlogo.cn" | "p.qlogo.cn") => (
            avatars::runtime(),
            &AVATAR_ORIGINAL_CLIENT,
            &AVATAR_ORIGINAL_ACTIVE,
        ),
        Some(CDN_HOST) => (
            announcement_runtime(),
            &ANNOUNCEMENT_CLIENT,
            &ANNOUNCEMENT_ACTIVE,
        ),
        _ => return Err(FAILED),
    };
    let runtime = runtime.ok_or(FAILED)?;
    let client = client
        .get_or_init(|| {
            Client::builder()
                .https_only(true)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(4))
                .timeout(Duration::from_secs(12))
                .build()
                .ok()
        })
        .as_ref()
        .ok_or(FAILED)?;
    let (sender, receiver) = oneshot::channel();
    let task = runtime.spawn(async move {
        let result = async {
            let permit = active.acquire().await.map_err(|_| FAILED)?;
            let bytes = crate::media::download_image(client, url)
                .await?
                .ok_or(FAILED)?;
            runtime
                .spawn_blocking(move || {
                    // 关闭资料页会取消外层任务，但已开始的阻塞解码仍需占用许可。
                    let _permit = permit;
                    convert(bytes)
                })
                .await
                .map_err(|_| FAILED)?
        }
        .await;
        if sender.send(result).is_ok() {
            wake.wake();
        }
    });
    Ok(Job {
        receiver,
        abort: task.abort_handle(),
    })
}

fn announcement_runtime() -> Option<&'static Runtime> {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
}

pub fn announcement_bitmap(bytes: &[u8]) -> Option<cpui::Bitmap> {
    let scaled = crate::media::viewer::bounded_decode(bytes, 4096, 4_194_304)?
        .thumbnail(560, 320)
        .into_rgba8();
    cpui::Bitmap::from_rgba(scaled.width(), scaled.height(), scaled.into_raw())
}
