//! 查询和预览分开：翻页不必等大图解码，重排同一批原图也不必重新解码。

use crate::media::cache_overview::{self, Inventory, Query};
use cpui::{Bitmap, Ui};
use std::{
    path::PathBuf,
    sync::{
        Arc, OnceLock, Weak,
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
};

type Preview = OnceLock<Option<Bitmap>>;
struct Request {
    key: String,
    format: Option<String>,
    originals: bool,
    target: Weak<Preview>,
}

#[derive(Default)]
pub struct Page {
    pub inventory: Option<Inventory>,
    pub repaired: Option<usize>,
    pub loading: bool,
    pending: Option<Receiver<(Option<Inventory>, Option<usize>)>>,
    requests: Option<SyncSender<Request>>,
    previews: Vec<Option<Arc<Preview>>>,
}

impl Page {
    pub fn load(
        &mut self,
        ui: &Ui<'_>,
        root: Option<PathBuf>,
        originals: bool,
        query: Query,
        repair: bool,
    ) {
        if self.requests.is_none()
            && let Some(dir) = root.clone()
        {
            self.requests = preview_worker(ui, dir);
        }
        let waker = ui.waker();
        let (send, receive) = mpsc::channel();
        // 替换接收端后，旧请求即使更晚完成也不能覆盖当前页。
        self.pending = std::thread::Builder::new()
            .name("ica-cache-page".into())
            .spawn(move || {
                let repaired = repair.then(|| cache_overview::refresh_metadata(root.as_deref()));
                let inventory = cache_overview::read_page(root.as_deref(), originals, &query);
                let _ = send.send((inventory, repaired));
                waker.wake();
            })
            .ok()
            .map(|_| receive);
        self.loading = self.pending.is_some();
        if !self.loading {
            self.inventory = None;
        }
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.pending else {
            return;
        };
        let (inventory, repaired) = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => (None, None),
        };
        self.pending = None;
        self.loading = false;
        self.repaired = repaired;
        // 只保留仍在本页的缩略图。按键和格式匹配，不能按排序前的行号复用。
        self.previews = inventory
            .iter()
            .flat_map(|i| &i.recent)
            .map(|item| {
                let index = self.inventory.as_ref()?.recent.iter().position(|old| {
                    old.key == item.key && old.format == item.format && old.bytes == item.bytes
                })?;
                self.previews[index].take()
            })
            .collect();
        self.inventory = inventory;
    }

    pub fn preview(&mut self, ui: &mut Ui<'_>, index: usize, originals: bool, alt: &str) {
        let slot = &mut self.previews[index];
        if slot.is_none()
            && let Some(tx) = &self.requests
        {
            let item = &self.inventory.as_ref().unwrap().recent[index];
            let image = Arc::new(OnceLock::new());
            let request = Request {
                key: item.key.clone(),
                format: item.format.clone(),
                originals,
                target: Arc::downgrade(&image),
            };
            match tx.try_send(request) {
                Ok(()) => *slot = Some(image),
                Err(TrySendError::Full(_)) => {
                    ui.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(TrySendError::Disconnected(_)) => self.requests = None,
            }
        }
        let state = slot.as_ref().and_then(|image| image.get());
        ui.stack()
            .size(48, 44)
            .center()
            .overflow_hidden()
            .children(|ui| match state {
                Some(Some(bitmap)) => {
                    let (w, h) = bitmap.size();
                    let scale = (48. / w as f32).min(44. / h as f32);
                    ui.image(bitmap)
                        .size((w as f32 * scale).max(1.), (h as f32 * scale).max(1.))
                        .alt(alt);
                }
                None if self.requests.is_some() => {
                    ui.text("…").muted();
                }
                _ => {
                    ui.text("—").muted();
                }
            });
    }
}

/// 每窗只有一个解码线程。任务不持有行的强引用，旧页排队的请求会被跳过。
fn preview_worker(ui: &Ui<'_>, root: PathBuf) -> Option<SyncSender<Request>> {
    let (tx, requests) = mpsc::sync_channel::<Request>(32);
    let waker = ui.waker();
    std::thread::Builder::new()
        .name("ica-cache-preview".into())
        .spawn(move || {
            for request in requests {
                if let Some(target) = request.target.upgrade() {
                    let image = cache_overview::thumbnail(
                        &root,
                        request.originals,
                        &request.key,
                        request.format.as_deref(),
                    );
                    let _ = target.set(image);
                    waker.wake();
                }
            }
        })
        .ok()?;
    Some(tx)
}
