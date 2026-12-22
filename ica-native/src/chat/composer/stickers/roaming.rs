//! 漫游列表和首帧缓存按 Bridge 连接槽隔离，只从当前视口调度有限的图片。

#[cfg(test)]
#[path = "tests/roaming.rs"]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use cpui::{Bitmap, Ui};
use reqwest::{Client, Url, redirect};
use serde_json::{Value, json};

use crate::chat::composer::stickers::{RemoteSticker, make_thumb};
use crate::ica::IcaCommand;
use crate::media::{download_image, roaming_preview_url};

const MAX_PENDING: usize = 4;
const MAX_LIST: usize = 1024;
const CACHE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub struct Library {
    attempted: bool,
    pub loading: bool,
    pub failed: bool,
    pub items: Vec<RemoteSticker>,
    // 自动拉取失败或旧缓存已淘汰，不逐帧重试；点击格子或刷新仍有入口。
    deferred: HashSet<String>,
}

type Thumbnail = (Arc<[u8]>, Bitmap);
type Download = Option<Thumbnail>;

struct Pending {
    account: Option<usize>,
    url: String,
    result: mpsc::Receiver<Download>,
    #[cfg(test)]
    test_completion: mpsc::Sender<Download>,
}

#[derive(Default)]
pub struct Roaming {
    libraries: HashMap<usize, Library>,
    pending: Vec<Pending>,
    cache_order: VecDeque<(usize, String)>,
}

impl Roaming {
    pub fn library(&mut self, account: usize) -> &Library {
        self.libraries.entry(account).or_default()
    }

    pub fn reset(&mut self, account: usize) {
        self.libraries.remove(&account);
        self.cache_order.retain(|(owner, _)| *owner != account);
        for request in &mut self.pending {
            if request.account == Some(account) {
                // 已启动的任务仍占并发配额，但晚到结果不会落进重新登录的账号。
                request.account = None;
            }
        }
    }

    pub fn request_list(&mut self, account: usize, refresh: bool) -> Option<IcaCommand> {
        let library = self.libraries.entry(account).or_default();
        if library.loading || library.attempted && !refresh {
            return None;
        }
        library.attempted = true;
        library.loading = true;
        library.failed = false;
        Some(IcaCommand::SocketApiCall {
            event: "getRoamingStamp".into(),
            args: vec![json!(refresh)],
            expect_ack: true,
        })
    }

    pub fn list_failed(&mut self, account: usize) {
        if let Some(library) = self.libraries.get_mut(&account).filter(|item| item.loading) {
            library.loading = false;
            library.failed = true;
        }
    }

    pub fn list_received(&mut self, account: usize, reply: &Value) {
        let Some(library) = self.libraries.get_mut(&account).filter(|item| item.loading) else {
            return;
        };
        library.loading = false;
        let mut unique = HashSet::new();
        let rows = reply
            .get(0)
            .and_then(Value::as_array)
            .or_else(|| reply.as_array());
        let urls: Vec<_> = rows
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let url = row.as_str().or_else(|| row.get("url")?.as_str())?;
                (url.len() <= 8192
                    && (url.starts_with("https://") || url.starts_with("http://"))
                    && unique.insert(url))
                .then_some(url)
            })
            .take(MAX_LIST)
            .collect();
        let mut old: HashMap<_, _> = std::mem::take(&mut library.items)
            .into_iter()
            .map(|item| (item.url.clone(), item))
            .collect();
        library.items = urls
            .into_iter()
            .map(|url| {
                old.remove(url).unwrap_or_else(|| RemoteSticker {
                    url: url.to_owned(),
                    thumb_url: url.to_owned(),
                    bytes: None,
                    thumb: None,
                    loading: self
                        .pending
                        .iter()
                        .any(|job| job.account == Some(account) && job.url == url),
                })
            })
            .collect();
        library.deferred.clear();
        self.cache_order
            .retain(|(owner, url)| *owner != account || !old.contains_key(url));
    }

    pub fn fetch_visible(&mut self, ui: &Ui<'_>, account: usize, visible: Range<usize>) {
        for index in visible {
            if self.pending.len() >= MAX_PENDING {
                break;
            }
            self.start(ui, account, index, true);
        }
    }

    pub fn fetch_one(&mut self, ui: &Ui<'_>, account: usize, url: &str) -> bool {
        let index = self
            .libraries
            .get(&account)
            .and_then(|library| library.items.iter().position(|item| item.url == url));
        index.is_some_and(|index| self.start(ui, account, index, false))
    }

    fn start(&mut self, ui: &Ui<'_>, account: usize, index: usize, automatic: bool) -> bool {
        if self.pending.len() >= MAX_PENDING {
            return false;
        }
        let Some(library) = self.libraries.get_mut(&account) else {
            return false;
        };
        let Some(item) = library.items.get_mut(index) else {
            return false;
        };
        if item.loading || item.thumb.is_some() || automatic && library.deferred.contains(&item.url)
        {
            return false;
        }
        let url = roaming_preview_url(&item.url).or_else(|| {
            if automatic {
                return None;
            }
            let url = Url::parse(&item.url).ok()?;
            (matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none())
            .then_some(url)
        });
        let Some(url) = url else {
            library.deferred.insert(item.url.clone());
            return false;
        };
        let (sender, result) = mpsc::channel();
        #[cfg(test)]
        let test_completion = sender.clone();
        if !cfg!(test) {
            let waker = ui.waker();
            let spawned = std::thread::Builder::new()
                .name("ica-roaming-thumb".into())
                .spawn(move || {
                    let _ = sender.send(download_thumb(url));
                    waker.wake();
                });
            if spawned.is_err() {
                library.deferred.insert(item.url.clone());
                return false;
            }
        }
        item.loading = true;
        self.pending.push(Pending {
            account: Some(account),
            url: item.url.clone(),
            result,
            #[cfg(test)]
            test_completion,
        });
        true
    }

    pub fn poll(&mut self) {
        let mut index = 0;
        let mut cached = false;
        while let Some(job) = self.pending.get(index) {
            let result = match job.result.try_recv() {
                Ok(value) => value,
                Err(mpsc::TryRecvError::Disconnected) => None,
                Err(mpsc::TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
            };
            let job = self.pending.swap_remove(index);
            let Some(account) = job.account else { continue };
            let Some(library) = self.libraries.get_mut(&account) else {
                continue;
            };
            let Some(item) = library.items.iter_mut().find(|entry| entry.url == job.url) else {
                continue;
            };
            item.loading = false;
            if let Some((bytes, thumb)) = result {
                item.bytes = Some(bytes);
                item.thumb = Some(thumb);
                library.deferred.remove(&item.url);
                self.cache_order.push_back((account, job.url));
                cached = true;
            } else {
                library.deferred.insert(job.url);
            }
        }
        if cached {
            self.trim_cache();
        }
    }

    fn trim_cache(&mut self) {
        let mut bytes: usize = self
            .libraries
            .values()
            .flat_map(|library| &library.items)
            .map(cache_bytes)
            .sum();
        while bytes > CACHE_BYTES {
            let Some((owner, url)) = self.cache_order.pop_front() else {
                break;
            };
            if let Some(library) = self.libraries.get_mut(&owner)
                && let Some(item) = library.items.iter_mut().find(|entry| entry.url == url)
            {
                bytes -= cache_bytes(item);
                item.bytes = None;
                item.thumb = None;
                library.deferred.insert(url);
            }
        }
    }
}

fn cache_bytes(item: &RemoteSticker) -> usize {
    item.bytes.as_ref().map_or(0, |data| data.len())
        + item.thumb.as_ref().map_or(0, |img| {
            let (w, h) = img.size();
            (w * h * 4) as usize
        })
}

fn download_thumb(url: Url) -> Download {
    let client = Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(15))
        .build()
        .ok()?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let bytes = rt.block_on(download_image(&client, url)).ok()??;
    let thumb = make_thumb(&bytes)?;
    Some((bytes.into(), thumb))
}
