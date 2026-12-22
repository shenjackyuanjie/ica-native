//! 在独立看图窗打开图片时，才在独立的有界预算下读取磁盘原图。

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

use cpui::{Bitmap, Ui};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::media::{ChatImageLimit, archive};

// 单独缓存的原图使用同一像素预算，只允许一个看图窗持有；解码工作结束才释放名额。
static ORIGINAL: Semaphore = Semaphore::const_new(1);

#[derive(Default)]
pub enum View {
    #[default]
    Idle,
    Loading(mpsc::Receiver<Option<FullImage>>),
    Ready(FullImage),
    Busy,
    Unavailable,
}

pub struct FullImage {
    bitmap: Bitmap,
    _permit: SemaphorePermit<'static>,
}

pub fn cached_limit(limit: ChatImageLimit) -> bool {
    matches!(
        limit,
        ChatImageLimit::LocalPreview | ChatImageLimit::ArchivedOriginal
    )
}

pub fn decode(path: &Path) -> Option<Bitmap> {
    let bytes = archive::read_bounded(path, crate::media::CHAT_IMAGE_BUFFER_BYTES as u64)?;
    let pixels = super::decode_within(
        &bytes,
        8192,
        super::IMAGE_DECODE_PIXELS,
        super::IMAGE_DECODE_BYTES,
        true,
    )
    .ok()?
    .into_rgba8();
    Bitmap::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())
}

impl View {
    pub fn load(&mut self, ui: &Ui<'_>, path: PathBuf) {
        if matches!(self, Self::Ready(_) | Self::Loading(_)) {
            return;
        }
        let Ok(permit) = ORIGINAL.try_acquire() else {
            *self = Self::Busy;
            return;
        };
        let (tx, rx) = mpsc::channel();
        let waker = ui.waker();
        let launch = std::thread::Builder::new()
            .name("ica-cached-original".into())
            .spawn(move || {
                let result = decode(&path).map(|bitmap| FullImage {
                    bitmap,
                    _permit: permit,
                });
                if tx.send(result).is_ok() {
                    waker.wake();
                }
            });
        *self = if launch.is_ok() {
            Self::Loading(rx)
        } else {
            Self::Unavailable
        };
    }

    /// 返回是否刚刚从缩略图升级为原图。
    pub fn poll(&mut self) -> bool {
        let Self::Loading(receiver) = self else {
            return false;
        };
        *self = match receiver.try_recv() {
            Ok(Some(image)) => Self::Ready(image),
            Ok(None) | Err(mpsc::TryRecvError::Disconnected) => Self::Unavailable,
            Err(mpsc::TryRecvError::Empty) => return false,
        };
        matches!(self, Self::Ready(_))
    }

    pub fn bitmap(&self) -> Option<&Bitmap> {
        match self {
            Self::Ready(image) => Some(&image.bitmap),
            _ => None,
        }
    }

    pub fn controls(&self, ui: &mut Ui<'_>) -> bool {
        match self {
            Self::Idle => ui.button("查看原图").small().clicked(),
            Self::Busy => ui
                .button("重试原图")
                .small()
                .tooltip("已有看图窗在加载或显示原图，关闭它后可重试")
                .clicked(),
            Self::Loading(_) => {
                ui.spinner();
                ui.text("正在打开原图").text_sm();
                false
            }
            Self::Unavailable => {
                ui.text("缩略图")
                    .text_sm()
                    .tooltip("内置查看器无法显示原图，可用系统查看器打开或另存");
                false
            }
            Self::Ready(_) => {
                ui.text("原图").text_sm();
                false
            }
        }
    }
}
