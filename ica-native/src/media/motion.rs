//! GIF 与动画 PNG 只在有可见消费者时安排下一帧，不设常驻定时器。后台解码受并发和累计像素限制。

#[cfg(test)]
#[path = "tests/motion.rs"]
mod tests;

use cpui::{Bitmap, Ui};
use image::{
    AnimationDecoder, ImageDecoder, Limits,
    codecs::{gif::GifDecoder, png::PngDecoder},
};
use std::{
    collections::VecDeque,
    io::Cursor,
    sync::{Arc, Mutex, OnceLock, Weak, mpsc},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MAX_FRAME_PIXELS: u64 = 1024 * 1024;
const MAX_CLIP_PIXELS: u64 = 8 * 1024 * 1024;
// 将后台解码的累计工作量与常驻帧缓存分开限制，缩放不能绕过源像素上限。
const MAX_GIF_DECODE_PIXELS: u64 = 64 * 1024 * 1024;
// RGBA 帧共用 64 MiB（16M 像素 × 4 字节），沿用旧客户端的动图缓存上限。
const MAX_CACHE_PIXELS: u64 = 16 * 1024 * 1024;
const MAX_FRAMES: usize = 120;
const MAX_ENTRIES: usize = 32;

struct Clip {
    frames: Vec<(u64, Bitmap)>,
    pixels: u64,
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

fn animated(bytes: &[u8]) -> bool {
    matches!(bytes.get(..6), Some(b"GIF87a" | b"GIF89a")) || bytes.starts_with(PNG_SIGNATURE)
}

/// 只扫描帧头，按完整画布计算开销。帧先合成再缩放，保留局部更新和透明处置语义。
fn gif_cache_size(bytes: &[u8], w: u32, h: u32) -> Option<(u32, u32)> {
    let mut options = gif::DecodeOptions::new();
    options.skip_frame_decoding(true);
    let mut reader = options.read_info(bytes).ok()?;
    let mut count = 0_u64;
    while reader.next_frame_info().ok()?.is_some() {
        count += 1;
        if count > MAX_FRAMES as u64 {
            return None;
        }
    }
    let work = count * u64::from(w) * u64::from(h);
    if count < 2 || work > MAX_GIF_DECODE_PIXELS {
        return None;
    }
    if work <= MAX_CLIP_PIXELS {
        return Some((w, h));
    }
    let scale = (MAX_CLIP_PIXELS as f64 / work as f64).sqrt();
    Some(((f64::from(w) * scale) as u32, (f64::from(h) * scale) as u32))
}

impl Clip {
    fn decode(bytes: &[u8]) -> Option<Self> {
        if matches!(bytes.get(..6), Some(b"GIF87a" | b"GIF89a")) {
            let mut decoder = GifDecoder::new(Cursor::new(bytes)).ok()?;
            let (w, h) = decoder.dimensions();
            let pixels = u64::from(w) * u64::from(h);
            if !(1..=MAX_FRAME_PIXELS).contains(&pixels) {
                return None;
            }
            let mut limits = Limits::default();
            limits.max_image_width = Some(2048);
            limits.max_image_height = Some(2048);
            limits.max_alloc = Some(16 * 1024 * 1024);
            decoder.set_limits(limits).ok()?;
            let cache_size = gif_cache_size(bytes, w, h)?;
            return Self::collect(decoder, (w, h), cache_size);
        }
        // APNG 与 GIF 共用帧数、单帧与整段像素预算；静态 PNG 在这里解不出多帧，自然落回静图。
        let mut decoder = PngDecoder::new(Cursor::new(bytes)).ok()?;
        let (w, h) = decoder.dimensions();
        let pixels = u64::from(w) * u64::from(h);
        if !(1..=MAX_FRAME_PIXELS).contains(&pixels) {
            return None;
        }
        let mut limits = Limits::default();
        limits.max_image_width = Some(2048);
        limits.max_image_height = Some(2048);
        limits.max_alloc = Some(16 * 1024 * 1024);
        decoder.set_limits(limits).ok()?;
        let frames = decoder.apng().ok()?;
        Self::collect(frames, (w, h), (w, h))
    }

    fn collect<'a, D: AnimationDecoder<'a>>(
        decoder: D,
        source: (u32, u32),
        (w, h): (u32, u32),
    ) -> Option<Self> {
        let pixels = u64::from(w) * u64::from(h);
        let mut frames = Vec::new();
        let mut end = 0;
        let mut total = 0;
        for frame in decoder.into_frames() {
            total += pixels;
            if frames.len() >= MAX_FRAMES || total > MAX_CLIP_PIXELS {
                return None;
            }
            let frame = frame.ok()?;
            let (num, den) = frame.delay().numer_denom_ms();
            end += u64::from((num / den.max(1)).clamp(40, 10_000));
            let image = frame.into_buffer();
            if image.dimensions() != source {
                return None;
            }
            let image = if source == (w, h) {
                image
            } else {
                image::imageops::resize(&image, w, h, image::imageops::FilterType::Nearest)
            };
            frames.push((end, Bitmap::from_rgba(w, h, image.into_raw())?));
        }
        (frames.len() > 1).then_some(Self {
            frames,
            pixels: total,
        })
    }

    fn sample(&self, elapsed: Duration) -> (Bitmap, Duration) {
        let total = self.frames.last().unwrap().0;
        let t = elapsed.as_millis() as u64 % total;
        let index = self.frames.partition_point(|(end, _)| *end <= t);
        let (end, image) = &self.frames[index];
        (image.clone(), Duration::from_millis(end - t))
    }
}

enum State {
    Decoding(mpsc::Receiver<(Option<Clip>, OwnedSemaphorePermit)>),
    Ready(Clip),
    Static,
}

pub struct Motion {
    entries: VecDeque<(Weak<[u8]>, State)>,
    slots: Arc<Semaphore>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            slots: Arc::new(Semaphore::new(1)),
        }
    }
}

impl Motion {
    // 后台任务在投递后继续占用名额，直到 UI 收取或废弃结果。即使滚出视口也及时结算。
    pub fn collect(&mut self) {
        self.entries.retain(|(key, _)| key.strong_count() != 0);
        let mut budget = MAX_CACHE_PIXELS;
        for (_, state) in self.entries.iter_mut().rev() {
            if let State::Decoding(rx) = state {
                match rx.try_recv() {
                    Ok((Some(clip), _)) => *state = State::Ready(clip),
                    Ok((None, _)) | Err(mpsc::TryRecvError::Disconnected) => *state = State::Static,
                    Err(mpsc::TryRecvError::Empty) => continue,
                }
            }
            if let State::Ready(clip) = state {
                if clip.pixels <= budget {
                    budget -= clip.pixels;
                } else {
                    // 本轮缓存中降为静图，避免密集动图在视口内相互驱逐并重复解码。
                    *state = State::Static;
                }
            }
        }
    }

    pub fn frame(
        &mut self,
        ui: &mut Ui<'_>,
        bytes: &Arc<[u8]>,
        elapsed: Duration,
    ) -> Option<(Bitmap, Duration)> {
        if ui.theme().motion == 0.0 || bytes.len() > 8 * 1024 * 1024 || !animated(bytes) {
            return None;
        }
        let key = Arc::downgrade(bytes);
        self.collect();
        let state = if let Some(index) = self.entries.iter().position(|(id, _)| id.ptr_eq(&key)) {
            self.entries.remove(index)?.1
        } else {
            let permit = self.slots.clone().try_acquire_owned().ok()?;
            let (tx, rx) = mpsc::channel();
            let wake = ui.waker();
            let source = bytes.clone();
            let job = std::thread::Builder::new()
                .name("gif".into())
                .spawn(move || {
                    let clip = Clip::decode(&source);
                    drop(source);
                    let _ = tx.send((clip, permit));
                    wake.wake();
                });
            if job.is_ok() {
                State::Decoding(rx)
            } else {
                State::Static
            }
        };
        let frame = if let State::Ready(clip) = &state {
            Some(clip.sample(elapsed))
        } else {
            None
        };
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back((key, state));
        frame
    }
}

/// 不持有 Viewer 的渲染点（如消息正文里的超级表情）共用一份动图缓存。
///
/// 帧数、单帧与整段像素、条目上限与查看器里的 Motion 完全一致；每次取帧都会回收失效条目。
pub fn shared_frame(ui: &mut Ui<'_>, bytes: &Arc<[u8]>) -> Option<(Bitmap, Duration)> {
    static SHARED: OnceLock<Mutex<Motion>> = OnceLock::new();
    let mut motion = SHARED
        .get_or_init(|| Mutex::new(Motion::default()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    motion.frame(ui, bytes, ui.elapsed())
}
