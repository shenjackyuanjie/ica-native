//! 仅连接模式显式开启后，为可见会话和发言人按数字身份请求官方头像。
//! 占位、失败和未启用都返回 None；关闭立即丢弃所有正在下载和已缓存的数据。

#[cfg(test)]
#[path = "tests/avatars.rs"]
mod tests;

use crate::{model::Room, viewer::bounded_decode};
use cpui::Bitmap;
use image::RgbaImage;
use reqwest::{Client, StatusCode};
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{runtime::Runtime, sync::oneshot, task::AbortHandle};

const MAX_ACTIVE: usize = 3;
const MAX_CACHE: usize = 192;
const MAX_BYTES: usize = 1024 * 1024;
const RETRY_AFTER: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    account: usize,
    id: i64,
}

impl Key {
    fn new(room: &Room, sender: Option<i64>) -> Option<Self> {
        let id = match sender {
            Some(id) if id > 0 => id,
            Some(_) => return None,
            None if room.group == (room.remote_id < 0) => room.remote_id,
            None => return None,
        };
        (id != 0 && id != i64::MIN).then_some(Self {
            account: room.account,
            id,
        })
    }

    fn address(self) -> String {
        if self.id < 0 {
            let group = self.id.unsigned_abs();
            format!("https://p.qlogo.cn/gh/{group}/{group}/0")
        } else {
            format!("https://q1.qlogo.cn/g?b=qq&nk={}&s=140", self.id)
        }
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
                .map(Entry::Ready)
                .unwrap_or(Entry::Failed(now + RETRY_AFTER));
            if self.entries.len() == MAX_CACHE {
                self.entries.pop_front();
            }
            self.entries.push_back((job.key, entry));
            false
        });
    }
}

#[derive(Default)]
pub struct Avatars(RefCell<Option<Cache>>);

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
        runtime: &Runtime,
        wake: Arc<dyn Fn() + Send + Sync>,
        room: &Room,
        sender: Option<i64>,
    ) -> Option<Bitmap> {
        let mut state = self.0.borrow_mut();
        let cache = state.as_mut()?;
        let key = Key::new(room, sender)?;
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
        let client = cache.client.clone();
        let (tx, result) = oneshot::channel();
        let task = runtime.spawn(async move {
            let outcome = tokio::time::timeout(Duration::from_secs(9), fetch(&client, key))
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
    let client = client
        .get_or_init(|| {
            Client::builder()
                .https_only(true)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(8))
                .build()
                .ok()
        })
        .as_ref()?;
    let mut response = client.get(key.address()).send().await.ok()?;
    if response.status() != StatusCode::OK
        || response
            .content_length()
            .is_some_and(|n| n > MAX_BYTES as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_BYTES - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || thumbnail(&bytes))
        .await
        .ok()?
}

fn thumbnail(bytes: &[u8]) -> Option<RgbaImage> {
    let image = bounded_decode(bytes, 1024, 1024 * 1024)?;
    Some(image.thumbnail(96, 96).into_rgba8())
}
