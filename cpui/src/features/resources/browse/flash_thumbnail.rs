//! 闪传目录缩略图：按可见行与当前预览分别缓存，只请求 `GetFileList` 的缩略图地址。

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
const MAX_TILES: usize = 96;
const MAX_PREVIEWS: usize = 3;
const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 1536;
const TILE_SIDE: u32 = 256;
const PREVIEW_SIDE: u32 = 768;

/// 只缓存本目录的缩略图；目录或账号换绑时丢弃，正在下载的请求会被取消。
#[derive(Default)]
pub struct Thumbnails {
    pending: Vec<Pending>,
    tiles: Cache,
    previews: Cache,
}

type Cache = VecDeque<(usize, Cached)>;

#[derive(Clone)]
enum Cached {
    Ready(Thumbnail),
    Failed,
}

impl Cached {
    fn bitmap(self) -> Option<Bitmap> {
        match self {
            Self::Ready(thumb) => Some(thumb.bitmap),
            Self::Failed => None,
        }
    }
}

struct Pending {
    row: usize,
    size: Size,
    rx: oneshot::Receiver<Option<Thumbnail>>,
    task: AbortHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    Tile,
    Preview,
}

#[derive(Clone)]
struct Thumbnail {
    bitmap: Bitmap,
    /// 原始缩略图未因列表缓存上限而缩小，可直接在查看器里复用。
    complete: bool,
}

pub enum Preview {
    Ready(Bitmap),
    Loading,
    Unavailable,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Thumbnails {
    #[cfg(test)]
    pub fn seed_tile(&mut self, row: usize, bitmap: Bitmap) {
        self.tiles.push_back((
            row,
            Cached::Ready(Thumbnail {
                bitmap,
                complete: true,
            }),
        ));
    }

    /// 有效、失败都缓存，避免坏地址被每帧重复请求。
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
            let (cache, limit) = match job.size {
                Size::Tile => (&mut self.tiles, MAX_TILES),
                Size::Preview => (&mut self.previews, MAX_PREVIEWS),
            };
            if cache.len() >= limit {
                cache.pop_front();
            }
            cache.push_back((job.row, bitmap.map_or(Cached::Failed, Cached::Ready)));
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
        if let Some(bitmap) = cached(&mut self.previews, row).and_then(Cached::bitmap) {
            return Some(bitmap);
        }
        if let Some(hit) = cached(&mut self.tiles, row) {
            return hit.bitmap();
        }
        if fetch
            && self
                .pending
                .iter()
                .filter(|job| job.size == Size::Tile)
                .count()
                < MAX_PENDING
            && !self
                .pending
                .iter()
                .any(|job| job.row == row && job.size == Size::Tile)
            && let Some(url) = thumbnail_url(entry, TILE_SIDE)
        {
            self.start(ui, row, Size::Tile, url, None);
        }
        None
    }

    /// 查看器只请求当前项，并有独立名额，不在三个列表请求后排队。
    pub fn preview(&mut self, ui: &Ui<'_>, row: usize, entry: &FlashEntry, fetch: bool) -> Preview {
        self.pending
            .retain(|job| job.size == Size::Tile || job.row == row);
        let small = cached(&mut self.tiles, row);
        let placeholder = || {
            small
                .clone()
                .and_then(Cached::bitmap)
                .map_or(Preview::Unavailable, Preview::Ready)
        };
        if let Some(hit) = cached(&mut self.previews, row) {
            return hit.bitmap().map_or_else(placeholder, Preview::Ready);
        }
        let Some(best) = thumbnail_url(entry, PREVIEW_SIDE) else {
            return placeholder();
        };
        let tile_url = thumbnail_url(entry, TILE_SIDE);
        let same_source = tile_url.as_ref() == Some(&best);
        if same_source
            && matches!(
                small,
                Some(Cached::Failed | Cached::Ready(Thumbnail { complete: true, .. }))
            )
        {
            return placeholder();
        }
        if !fetch {
            return placeholder();
        }
        let loading = self
            .pending
            .iter()
            .any(|job| job.row == row && (job.size == Size::Preview || same_source))
            || self.start(
                ui,
                row,
                Size::Preview,
                best,
                tile_url.filter(|_| !same_source && small.is_none()),
            );
        match placeholder() {
            Preview::Unavailable if loading => Preview::Loading,
            state => state,
        }
    }

    pub fn close_preview(&mut self) {
        self.pending.retain(|job| job.size == Size::Tile);
    }

    fn start(
        &mut self,
        ui: &Ui<'_>,
        row: usize,
        size: Size,
        url: Url,
        fallback: Option<Url>,
    ) -> bool {
        let Some(runtime) = runtime() else {
            return false;
        };
        let (tx, rx) = oneshot::channel();
        let waker = ui.waker();
        let task = runtime.spawn(async move {
            let side = match size {
                Size::Tile => TILE_SIDE,
                Size::Preview => PREVIEW_SIDE,
            };
            let mut result = download(url, side).await;
            if result.is_none()
                && let Some(url) = fallback
            {
                result = download(url, side).await;
            }
            let _ = tx.send(result);
            waker.wake();
        });
        self.pending.push(Pending {
            row,
            size,
            rx,
            task: task.abort_handle(),
        });
        true
    }
}

fn cached(cache: &mut Cache, row: usize) -> Option<Cached> {
    let pos = cache.iter().position(|(key, _)| *key == row)?;
    let hit = cache.remove(pos)?;
    let result = hit.1.clone();
    cache.push_back(hit);
    Some(result)
}

fn thumbnail_url(entry: &FlashEntry, target: u32) -> Option<Url> {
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
        .filter_map(|item| {
            let url = trusted_url(item.get("url")?.as_str()?)?;
            let side = ["width", "height"]
                .into_iter()
                .filter_map(|key| u32::try_from(item.get(key)?.as_u64()?).ok())
                .max()
                .filter(|&side| side <= MAX_IMAGE_SIDE)
                .unwrap_or_default();
            // 已标注尺寸时选够大而最省流量的版本；没有尺寸就沿用服务端顺序。
            let order = (
                side < target,
                if side < target { u32::MAX - side } else { side },
            );
            Some((order, url))
        })
        .min_by_key(|(order, _)| *order)
        .map(|(_, url)| url)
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

async fn download(url: Url, side: u32) -> Option<Thumbnail> {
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
    decode(&bytes, side)
}

fn decode(bytes: &[u8], side: u32) -> Option<Thumbnail> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let complete = image.width().max(image.height()) <= side;
    let pixels = if complete {
        image
    } else {
        image.thumbnail(side, side)
    }
    .into_rgba8();
    let bitmap = Bitmap::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())?;
    Some(Thumbnail { bitmap, complete })
}
