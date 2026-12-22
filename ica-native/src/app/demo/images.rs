//! 离线场景的合成图源：只返回随包图片，从不构造联网请求。

use std::sync::Arc;

use crate::{
    media::{ChatImageLimit, Quality, Remote, Request},
    model::{Picture, Room},
};

use super::stories::LAKE;

const BRIDGE: &[u8] = include_bytes!("city.png");
const SUMMIT: &[u8] = include_bytes!("summit.png");

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sample {
    Cached,
    RepeatBridge,
    RepeatLake,
    Forward,
    LargePreview,
    LargeBlank,
    Adjustable,
}

impl Sample {
    fn id(self) -> &'static str {
        match self {
            Self::Cached => "cached",
            Self::RepeatBridge => "repeat-bridge",
            Self::RepeatLake => "repeat-lake",
            Self::Forward => "forward",
            Self::LargePreview => "large-preview",
            Self::LargeBlank => "large-blank",
            Self::Adjustable => "adjustable",
        }
    }

    pub fn picture(self) -> Picture {
        let mut pic = Picture {
            remote: Some(Remote::demo(self.id())),
            ..Default::default()
        };
        if matches!(
            self,
            Self::LargePreview | Self::RepeatBridge | Self::RepeatLake
        ) {
            pic.preview = Some(self.thumbnail());
        }
        if matches!(self, Self::LargePreview | Self::LargeBlank) {
            pic.image_limit = Some(ChatImageLimit::PreviewMemory);
        }
        pic
    }

    pub fn of(pic: &Picture) -> Option<Self> {
        Some(match pic.remote.as_ref()?.demo_id()? {
            "cached" => Self::Cached,
            "repeat-bridge" => Self::RepeatBridge,
            "repeat-lake" => Self::RepeatLake,
            "forward" => Self::Forward,
            "large-preview" => Self::LargePreview,
            "large-blank" => Self::LargeBlank,
            "adjustable" => Self::Adjustable,
            _ => return None,
        })
    }

    pub fn original(self) -> &'static [u8] {
        match self {
            Self::Cached | Self::LargeBlank => SUMMIT,
            Self::RepeatLake | Self::Adjustable => LAKE,
            Self::RepeatBridge | Self::Forward | Self::LargePreview => BRIDGE,
        }
    }

    fn thumbnail(self) -> Arc<[u8]> {
        let bitmap = image::load_from_memory(self.original()).expect("随包演示图片有效");
        let mut png = std::io::Cursor::new(Vec::new());
        bitmap
            .thumbnail(160, 96)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("将演示缩略图编码到内存");
        png.into_inner().into()
    }

    pub fn repeat(pic: &Picture) -> bool {
        matches!(Self::of(pic), Some(Self::RepeatBridge | Self::RepeatLake))
    }

    pub fn for_save(remote: &Remote) -> Option<&'static [u8]> {
        match remote.demo_id()? {
            "large-preview" => Some(Self::LargePreview.original()),
            "large-blank" => Some(Self::LargeBlank.original()),
            _ => None,
        }
    }
}

/// 返回缓存样片的来源说明。其它样片只反馈是否有新结果。
pub enum Loaded {
    BuiltIn,
    CacheHit,
    CacheMiss,
}

pub fn reopen(room: &mut Room) {
    for pic in room.messages.iter_mut().flat_map(|msg| &mut msg.images) {
        if Sample::of(pic) == Some(Sample::Cached) {
            pic.bytes = None;
        }
    }
}

pub fn load(room: &mut Room, request: Request, limit: u64) -> Option<Loaded> {
    let room_id = room.id;
    let pic = room
        .messages
        .iter_mut()
        .find(|msg| msg.id == request.message && !msg.system && !msg.hidden)?
        .images
        .get_mut(request.index)?;
    let sample = Sample::of(pic)?;
    if pic.bytes.is_some() || (request.quality == Quality::Preview && pic.preview.is_some()) {
        return None;
    }
    if pic.image_limit.is_some_and(|reason| reason.blocks(limit)) {
        return None;
    }
    if sample == Sample::Adjustable && limit < 12 * 1024 * 1024 {
        pic.image_limit = Some(ChatImageLimit::Configured(limit));
        return Some(Loaded::BuiltIn);
    }
    pic.image_limit = None;
    if sample == Sample::Cached {
        let (bytes, hit) = crate::media::demo_cache(room_id, sample.original());
        pic.bytes = Some(bytes);
        return Some(if hit {
            Loaded::CacheHit
        } else {
            Loaded::CacheMiss
        });
    }
    if request.quality == Quality::Preview && sample != Sample::Adjustable {
        pic.preview = Some(sample.thumbnail());
    } else {
        pic.bytes = Some(Arc::from(sample.original()));
    }
    Some(Loaded::BuiltIn)
}
