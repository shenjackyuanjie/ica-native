//! 闪传列表缩略图：只使用 `GetFileList` 的现成地址，不请求原图。

#[cfg(test)]
#[path = "../tests/flash_thumbnail.rs"]
mod tests;

use super::FlashEntry;
use cpui::{Bitmap, Ui};
use image::{ImageReader, Limits};
use reqwest::{Client, Url, redirect};
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::runtime::{Builder, Runtime};
use tokio::sync::oneshot::{self, error::TryRecvError};
use tokio::task::AbortHandle;

const MAX_PENDING: usize = 3;
const MAX_CACHED: usize = 128;
const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 1536;
const THUMB_SIDE: u32 = 112;

/// 只缓存本目录的缩略图；目录或账号换绑时丢弃，正在下载的请求会被取消。
#[derive(Default)]
pub struct Thumbnails {
    pending: Vec<Pending>,
    cache: VecDeque<(usize, Option<Bitmap>)>,
}

struct Pending {
    row: usize,
    rx: oneshot::Receiver<Option<Bitmap>>,
    task: AbortHandle,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Thumbnails {
    /// 收割已完成的小图；有效、失败都缓存，避免坏地址被每帧重复请求。
    pub fn poll(&mut self) {
        let mut i = 0;
        while i < self.pending.len() {
            let bitmap = match self.pending[i].rx.try_recv() {
                Ok(bitmap) => bitmap,
                Err(TryRecvError::Closed) => None,
                Err(TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
            };
            let job = self.pending.swap_remove(i);
            if self.cache.len() >= MAX_CACHED {
                self.cache.pop_front();
            }
            self.cache.push_back((job.row, bitmap));
        }
    }

    /// 只在虚拟列表提交可见行时调用。不另外排队，空闲名额留给当前视口。
    pub fn visible(
        &mut self,
        ui: &Ui<'_>,
        row: usize,
        entry: &FlashEntry,
        fetch: bool,
    ) -> Option<Bitmap> {
        if let Some(pos) = self.cache.iter().position(|(key, _)| *key == row) {
            let hit = self.cache.remove(pos)?;
            let bitmap = hit.1.clone();
            self.cache.push_back(hit);
            return bitmap;
        }
        if fetch
            && self.pending.len() < MAX_PENDING
            && !self.pending.iter().any(|job| job.row == row)
            && let Some(url) = thumbnail_url(entry)
            && let Some(runtime) = runtime()
        {
            let (tx, rx) = oneshot::channel();
            let waker = ui.waker();
            let task = runtime.spawn(async move {
                let _ = tx.send(download(url).await);
                waker.wake();
            });
            self.pending.push(Pending {
                row,
                rx,
                task: task.abort_handle(),
            });
        }
        None
    }
}

fn thumbnail_url(entry: &FlashEntry) -> Option<Url> {
    if !entry.is_image() {
        return None;
    }
    // 官网直接使用 `file.thumbnail.urls[].url`；Bridge 的 list 原样保留该对象。
    // `url` / `physical` / `urls` 操作都不是这个缩略图字段，不拿它们当作回退。
    entry
        .extra
        .get("thumbnail")?
        .get("urls")?
        .as_array()?
        .iter()
        .take(8)
        .filter_map(|item| item.get("url")?.as_str())
        .find_map(trusted_url)
}

fn trusted_url(raw: &str) -> Option<Url> {
    if raw.len() > 4096 {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?;
    let tencent_media = matches!(
        host,
        "multimedia.qfile.qq.com"
            | "multimedia.nt.qq.com"
            | "multimedia.nt.qq.com.cn"
            | "qq.ugcimg.cn"
    ) || [
        ".qpic.cn",
        ".gtimg.cn",
        ".gtimg.com",
        "-download.ftn.qq.com",
    ]
    .iter()
    .any(|suffix| host.ends_with(suffix));
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && tencent_media)
        .then_some(url)
}

fn runtime() -> Option<&'static Runtime> {
    // CPUI 在原生 UI 线程绘制，不在 Tokio 上下文内；小图单独调度，不占 Bridge 或原文件下载的线程。
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("ica-flash-thumb")
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
}

fn client() -> Option<&'static Client> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .timeout(Duration::from_secs(8))
                .redirect(redirect::Policy::none())
                .build()
                .ok()
        })
        .as_ref()
}

async fn download(url: Url) -> Option<Bitmap> {
    let mut response = client()?.get(url).send().await.ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|len| len > MAX_RESPONSE as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_RESPONSE - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Option<Bitmap> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let pixels = if image.width().max(image.height()) > THUMB_SIDE {
        image.thumbnail(THUMB_SIDE, THUMB_SIDE)
    } else {
        image
    }
    .into_rgba8();
    Bitmap::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())
}
