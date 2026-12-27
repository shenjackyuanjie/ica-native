//! 视频附件封面缩略图：只在附件进入可见列表时请求已提供的缩略图地址。

use std::{collections::HashMap, sync::OnceLock, time::Duration};

use cpui::{Bitmap, Waker};
use image::RgbaImage;
use reqwest::{Client, Url, redirect};
use tokio::{runtime::Runtime, sync::oneshot, task::AbortHandle};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_PENDING: usize = 3;
const MAX_ENTRIES: usize = 128;
const RETRY_AFTER: Duration = Duration::from_secs(120);

struct Pending {
    result: oneshot::Receiver<Option<RgbaImage>>,
    abort: AbortHandle,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

enum Entry {
    Ready(Bitmap),
    Failed(std::time::Instant),
}

/// UI 线程持有的封面缓存；网络请求和像素解码均在独立任务中完成。
#[derive(Default)]
pub struct VideoThumbnails {
    entries: HashMap<String, Entry>,
    pending: HashMap<String, Pending>,
}

impl VideoThumbnails {
    /// 返回已完成的封面；首次遇到地址只排队，不阻塞当前消息布局。
    pub fn get(&mut self, url: &str, waker: &Waker) -> Option<Bitmap> {
        self.poll();
        let url = crate::chat::history::web_link_target(url)?;
        let key = url.to_string();
        if let Some(entry) = self.entries.get(&key) {
            return match entry {
                Entry::Ready(bitmap) => Some(bitmap.clone()),
                Entry::Failed(until) if *until > std::time::Instant::now() => None,
                Entry::Failed(_) => None,
            };
        }
        if self.pending.len() < MAX_PENDING
            && !self.pending.contains_key(&key)
            && let Some(runtime) = runtime()
        {
            let (tx, result) = oneshot::channel();
            let wake = waker.clone();
            let task = runtime.spawn(async move {
                let image = download(url).await;
                let _ = tx.send(image);
                wake.wake();
            });
            self.pending.insert(
                key,
                Pending {
                    result,
                    abort: task.abort_handle(),
                },
            );
        }
        None
    }

    fn poll(&mut self) {
        let now = std::time::Instant::now();
        let mut finished = Vec::new();
        for (key, pending) in &mut self.pending {
            match pending.result.try_recv() {
                Ok(image) => finished.push((key.clone(), image)),
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => finished.push((key.clone(), None)),
            }
        }
        for (key, image) in finished {
            self.pending.remove(&key);
            if self.entries.len() >= MAX_ENTRIES
                && let Some(oldest) = self.entries.keys().next().cloned()
            {
                self.entries.remove(&oldest);
            }
            let entry = image
                .and_then(|image| {
                    Bitmap::from_rgba(image.width(), image.height(), image.into_raw())
                })
                .map_or(Entry::Failed(now + RETRY_AFTER), Entry::Ready);
            self.entries.insert(key, entry);
        }
        self.entries
            .retain(|_, entry| !matches!(entry, Entry::Failed(until) if *until <= now));
    }
}

fn runtime() -> Option<&'static Runtime> {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .thread_name("ica-video-thumbnails")
                .worker_threads(1)
                .max_blocking_threads(2)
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
                .redirect(redirect::Policy::none())
                .https_only(false)
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(8))
                .build()
                .ok()
        })
        .as_ref()
}

async fn download(url: Url) -> Option<RgbaImage> {
    let client = client()?.clone();
    let response = client.get(url).send().await.ok()?.error_for_status().ok()?;
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BYTES as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    let mut response = response;
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len().saturating_add(chunk.len()) > MAX_BYTES {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || {
        crate::media::viewer::bounded_decode(&bytes, 2048, 8 * 1024 * 1024)
            .map(|image| image.thumbnail(640, 360).into_rgba8())
    })
    .await
    .ok()
    .flatten()
}
