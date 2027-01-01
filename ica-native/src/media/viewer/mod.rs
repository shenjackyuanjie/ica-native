//! 内置图片查看器：每个独立窗口保留自己的图片与交互状态。

mod archived;
mod opened;
mod original;
mod placement;
mod rotation;
mod state;
#[cfg(test)]
#[path = "tests/viewer.rs"]
mod tests;
mod windows;
mod zoom;

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use cpui::Ui;
use image::{DynamicImage, ImageDecoder, ImageError, ImageReader, Limits, error::LimitErrorKind};

use crate::media::CHAT_IMAGE_BUFFER_BYTES;
use crate::model::{Chat, Message, Picture, Room};

pub use original::show;
pub use windows::{Open, Viewer};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Source {
    #[default]
    Chat,
    /// 已加载的本地消息按相册筛选结果翻页，但原图与定位仍沿用聊天数据。
    LocalGallery,
    /// 远端相册的消息编号仅在当前相册缓存中有效。
    Gallery,
    Forward(crate::chat::forward::ImageSource),
}

impl Source {
    pub fn uses_chat(self) -> bool {
        matches!(self, Self::Chat | Self::LocalGallery)
    }
}

/// 系统查看器待打开的原图来源键：账号、会话、消息与槽位。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SystemOriginal {
    pub account: usize,
    pub room: i64,
    pub message: u64,
    pub slot: usize,
}

/// 底部工具条高度；舞台按此行高扣减可视区。
pub const BAR: f32 = 56.0;

/// 静态图的解码缓冲预算；按每像素 4 字节为后续 RGBA 显示预留空间。
const IMAGE_DECODE_BYTES: u64 = 128 << 20;
const IMAGE_DECODE_PIXELS: u64 = IMAGE_DECODE_BYTES / 4;

/// 图片临时副本的唯一序号，避免同进程并发写同名临时文件。
static STAGE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 已在内存中的聊天图片：像素预算不变，超出时只尝试 JPEG 降采样。
/// 不提高下载、磁盘缓存、动图或其他解码入口的字节上限。
#[must_use]
pub fn display_image(bytes: &[u8], side: u16) -> Option<DynamicImage> {
    if bytes.len() > crate::model::MAX_INLINE_IMAGE_BYTES {
        return None;
    }
    let jpeg = bytes.starts_with(&[0xff, 0xd8]);
    // 大文件生成气泡时优先缩小解码，避免为了小图分配整幅像素。
    let scaled_first = jpeg && side <= 480 && bytes.len() > crate::model::MAX_IMAGE_BYTES;
    if scaled_first && let Some(image) = super::large_preview::jpeg(bytes, side) {
        return Some(image);
    }
    match decode_within(
        bytes,
        16_384,
        IMAGE_DECODE_PIXELS,
        IMAGE_DECODE_BYTES,
        false,
    ) {
        Ok(image) => Some(image),
        Err(DecodeFailure::Budget) if jpeg && !scaled_first => {
            super::large_preview::jpeg(bytes, side)
        }
        Err(_) => None,
    }
}

/// 普通预览在分配像素前同时检查边长和总量。
pub fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    decode_checked(bytes).ok()
}

#[derive(Debug, PartialEq, Eq)]
pub enum DecodeFailure {
    Budget,
    Unsupported,
    Invalid,
}

impl From<ImageError> for DecodeFailure {
    fn from(error: ImageError) -> Self {
        match error {
            ImageError::Limits(limit) => match limit.kind() {
                LimitErrorKind::DimensionError | LimitErrorKind::InsufficientMemory => Self::Budget,
                _ => Self::Unsupported,
            },
            ImageError::Unsupported(_) => Self::Unsupported,
            _ => Self::Invalid,
        }
    }
}

pub fn decode_checked(bytes: &[u8]) -> Result<DynamicImage, DecodeFailure> {
    if bytes.len() > CHAT_IMAGE_BUFFER_BYTES {
        return Err(DecodeFailure::Budget);
    }
    decode_within(
        bytes,
        16_384,
        IMAGE_DECODE_PIXELS,
        IMAGE_DECODE_BYTES,
        false,
    )
}

/// 压缩需要全幅像素，不能因放宽附件字节数而无限分配。原图发送不走这里。
///
/// # Errors
/// 超出边长、像素数或内存限制时返回 [`DecodeFailure::Budget`]；格式不支持或数据损坏时返回对应解码错误。
pub fn decode_for_compression(bytes: &[u8]) -> Result<DynamicImage, DecodeFailure> {
    const BUDGET: u64 = 128 << 20;
    decode_within(bytes, 16_384, BUDGET / 4, BUDGET, false)
}

pub fn bounded_decode(bytes: &[u8], side: u32, pixels_limit: u64) -> Option<DynamicImage> {
    decode_within(bytes, side, pixels_limit, 64 << 20, false).ok()
}

fn decode_within(
    bytes: &[u8],
    side: u32,
    pixels_limit: u64,
    decoded_limit: u64,
    orient: bool,
) -> Result<DynamicImage, DecodeFailure> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| DecodeFailure::Invalid)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some((pixels_limit * 8).min(decoded_limit));
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    if pixels == 0 {
        return Err(DecodeFailure::Invalid);
    }
    if pixels > pixels_limit || decoder.total_bytes() > decoded_limit {
        return Err(DecodeFailure::Budget);
    }
    let orientation = if orient {
        decoder.orientation().ok()
    } else {
        None
    };
    let mut image = DynamicImage::from_decoder(decoder)?;
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(image)
}

/// 不用数组下标或当前选中会话识别已打开图片：窗口存续期间列表可重排。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Origin {
    pub account: usize,
    pub room: i64,
    pub message: u64,
}

impl Origin {
    fn room(self, rooms: &[Room]) -> Option<&Room> {
        rooms
            .iter()
            .find(|r| r.account == self.account && r.id == self.room)
    }

    fn find(self, rooms: &[Room]) -> Option<&Message> {
        self.room(rooms)?
            .messages
            .iter()
            .find(|msg| msg.id == self.message && !msg.system && !msg.hidden)
    }
}

/// 仅在打开或内容失效时枚举会话，日常重绘只使用轻量的消息键和槽号。
pub fn room_pictures(messages: &[Message]) -> impl Iterator<Item = (u64, usize, &Picture)> {
    messages
        .iter()
        .filter(|m| !m.system && !m.hidden)
        .flat_map(|m| {
            m.images
                .iter()
                .enumerate()
                .map(move |(slot, pic)| (m.id, slot, pic))
        })
}

/// 可复制的图片链接：只有远程图有源地址，内嵌或本地图片没有。
pub fn source_url(picture: &Picture) -> Option<&str> {
    let remote = picture.remote.as_ref()?;
    remote.demo_id().is_none().then(|| remote.source_url())
}

/// 定位目标：原会话仍在、消息还在本地列表里，才允许跳回聊天。
/// 窗口存续期间会话可能重排或被关闭，所以每次重新按账号和会话键查找。
pub fn locate_target(rooms: &[Room], origin: Origin) -> Option<(usize, u64)> {
    let index = rooms
        .iter()
        .position(|room| room.account == origin.account && room.id == origin.room)?;
    let message = rooms[index]
        .messages
        .iter()
        .any(|message| message.id == origin.message && !message.system && !message.hidden);
    message.then_some((index, origin.message))
}

/// 系统查看器与图片拖出共享：把图片副本按内容哈希写到临时目录。
///
/// 只读取传入字节，不触碰查看器缓存或已接收图片的状态；失败由调用方提示。
pub fn stage_image_file(bytes: &[u8]) -> Result<PathBuf, &'static str> {
    stage_image_file_in(
        bytes,
        ica_config::paths::DataPaths::current().images_temp_dir(),
    )
}

pub fn stage_image_file_in(bytes: &[u8], dir: &Path) -> Result<PathBuf, &'static str> {
    if bytes.is_empty() {
        return Err("图片为空，无法创建临时副本");
    }
    if bytes.len() > CHAT_IMAGE_BUFFER_BYTES {
        return Err("图片超过大小上限，无法创建临时副本");
    }
    let format = image::guess_format(bytes).map_err(|_| "无法识别图片格式")?;
    let ext = match format {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        _ => "img",
    };
    let digest = {
        use sha2::Digest as _;
        hex::encode(sha2::Sha256::digest(bytes))
    };
    std::fs::create_dir_all(dir).map_err(|_| "无法创建临时图片目录")?;
    let path = dir.join(format!("{digest}.{ext}"));
    // 内容寻址：已有副本与本次字节逐字节一致才复用，残缺或被改动的旧文件不当作命中。
    if std::fs::read(&path).is_ok_and(|existing| existing == bytes) {
        return Ok(path);
    }
    // 先写到同目录的唯一临时名并落稳，再原子重命名；任一步失败都清掉临时文件，
    // 不留下半截的正式副本，也不覆盖仍然完好的已有文件。
    let sequence = STAGE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(
        ".{digest}.{ext}.{}.{sequence}.tmp",
        std::process::id()
    ));
    let staged = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create_new(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if staged.is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err("无法写入临时图片");
    }
    // 写好临时文件后再确认一次：期间若已有完好副本出现，直接复用它。
    if std::fs::read(&path).is_ok_and(|existing| existing == bytes) {
        let _ = std::fs::remove_file(&temp);
        return Ok(path);
    }
    // Windows 的 rename 不覆盖既有文件：只有确认正式路径上不是完好副本时才先移除它。
    if path.exists() && std::fs::remove_file(&path).is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err("无法写入临时图片");
    }
    if std::fs::rename(&temp, &path).is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err("无法写入临时图片");
    }
    Ok(path)
}

/// 用系统默认程序打开图片副本。
pub fn open_in_system_viewer(bytes: &[u8]) -> Result<(), &'static str> {
    let path = stage_image_file(bytes)?;
    open_image_path(&path)
}

fn open_image_path(path: &Path) -> Result<(), &'static str> {
    let app = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(app)
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|_| "无法启动系统图片查看器")
}

/// 按当前账号、远端会话和同一张图的来源定位原图缓存。
fn cached_original(chat: &Chat, origin: Origin, slot: usize) -> Option<PathBuf> {
    let room = origin.room(&chat.rooms)?;
    let pic = origin.find(&chat.rooms)?.images.get(slot)?;
    if !crate::media::original_save::eligible(pic) {
        return None;
    }
    let uid = chat.account_uid(origin.account)?;
    let key = pic.remote.as_ref()?.archive_key(uid, room.remote_id);
    crate::media::archive::find(
        &crate::media::archive::folder()?,
        &key,
        crate::media::large_preview::MAX_BYTES,
    )
}

/// 点击聊天图片且偏好为系统查看器时的入口。
///
/// 本地图片的 bytes 就是原图；远程图片只有 bytes（原图）已加载才直接打开。
/// 只有 preview 时绝不把预览当原图，只记下来源键，由 service_system_open 走原图加载。
pub fn click_for_system_viewer(
    ui: &mut Ui<'_>,
    viewer: &mut Viewer,
    origin: Origin,
    message: &Message,
    slot: usize,
) {
    let Some(pic) = message.images.get(slot) else {
        return;
    };
    if let Some(bytes) = pic.bytes.as_deref() {
        viewer.system_open = None;
        report_system_open(ui, open_in_system_viewer(bytes));
        return;
    }
    if pic.remote.is_none() {
        viewer.system_open = None;
        ui.toast("原图尚未就绪，无法用系统查看器打开").warning();
        return;
    }
    viewer.system_open = Some(SystemOriginal {
        account: origin.account,
        room: origin.room,
        message: message.id,
        slot,
    });
}

fn report_system_open(ui: &mut Ui<'_>, result: Result<(), &'static str>) {
    if let Err(error) = result {
        ui.toast(error).warning();
    }
}

/// 每帧推进系统查看器的待打开项：等原图字节到位后落盘并交系统默认程序，
/// 期间复用按会话账号鉴权的原图加载器；失败只提示并清除待办，不改图片缓存。
pub fn service_system_open(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(target) = chat.viewer.system_open else {
        return;
    };
    let Some(room_index) = chat
        .rooms
        .iter()
        .position(|room| room.account == target.account && room.id == target.room)
    else {
        chat.viewer.system_open = None;
        ui.toast("原会话已关闭，已取消用系统查看器打开").warning();
        return;
    };
    let reading = chat.preferences.committed_reading();
    let download_limit = reading.chat_image_limit_bytes();
    let (original, loading, error, limit, local) = {
        let picture = chat.rooms[room_index]
            .messages
            .iter()
            .find(|message| message.id == target.message && !message.system && !message.hidden)
            .and_then(|message| message.images.get(target.slot));
        let Some(pic) = picture else {
            chat.viewer.system_open = None;
            ui.toast("图片已失效，已取消用系统查看器打开").warning();
            return;
        };
        (
            pic.bytes.clone(),
            pic.loading,
            pic.error,
            pic.image_limit,
            pic.remote.is_none(),
        )
    };
    if let Some(bytes) = original {
        chat.viewer.system_open = None;
        report_system_open(ui, open_in_system_viewer(&bytes));
        return;
    }
    if local {
        chat.viewer.system_open = None;
        ui.toast("原图尚未就绪，无法用系统查看器打开").warning();
        return;
    }
    if loading {
        ui.request_repaint_after(std::time::Duration::from_millis(120));
        return;
    }
    let origin = Origin {
        account: target.account,
        room: target.room,
        message: target.message,
    };
    if limit.is_some_and(archived::cached_limit)
        && let Some(path) = cached_original(chat, origin, target.slot)
    {
        chat.viewer.system_open = None;
        report_system_open(ui, open_image_path(&path));
        return;
    }
    if let Some(failure) = limit.filter(|failure| failure.blocks(download_limit)) {
        chat.viewer.system_open = None;
        ui.toast(failure.message(ui)).warning();
        return;
    }
    if let Some(error) = error {
        chat.viewer.system_open = None;
        ui.toast(format!("原图加载失败：{error}")).warning();
        return;
    }
    let outcome = match chat.bridge.as_mut() {
        Some(bridge) => bridge.load_picture_with_limit(
            &mut chat.rooms[room_index],
            crate::media::Request {
                message: target.message,
                index: target.slot,
                quality: crate::media::Quality::Original,
            },
            Some(reading),
            true,
        ),
        None => Err("当前不在线，无法加载原图"),
    };
    if let Err(error) = outcome {
        chat.viewer.system_open = None;
        ui.toast(format!("无法加载原图：{error}")).warning();
        return;
    }
    ui.request_repaint_after(std::time::Duration::from_millis(120));
}
