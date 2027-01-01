//! 将一次选择或拖入视作一个批次；任意一张失败时保留原草稿，不隐式发送部分图片。
//!
//! 拖入沿用“自动识别类型”路径：图片直接进入图片草稿，其他单个文件进入普通文件
//! 草稿。普通文件发送只由回形针菜单中的显式入口触发，不在拖入聊天图片时额外弹出确认。
#[cfg(test)]
#[path = "tests/attachment.rs"]
mod tests;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::media::{
    large_preview,
    viewer::{self, DecodeFailure},
};
use crate::model::{MAX_DRAFT_IMAGE_BYTES, Picture};
use cpui::{Bitmap, FileDialog, FileDialogOutcome, Ui};

const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
const DEMO_IMAGES: [&[u8]; 3] = [
    include_bytes!("../../app/demo/city.png"),
    include_bytes!("../../app/demo/lake.png"),
    include_bytes!("../../app/demo/summit.png"),
];

/// 待入队的一张图：编码数据，以及发送时是否按表情走 QQ 的 as_sticker 通道。
pub type Queued = Result<(Arc<[u8]>, bool), &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Selection {
    Pictures,
    Auto,
    File,
}

pub const AUTO_LABEL: &str = "自动识别类型";
pub const FILE_LABEL: &str = "作为普通文件";

/// 始终保留原始编码字节；生成不了缩略图的大图也可按原图提交。
/// `as_sticker` 由入口来源决定，不根据格式或尺寸猜测，恢复时也不能丢失该语义。
pub struct Pending {
    pub bytes: Arc<[u8]>,
    pub thumbnail: Option<Bitmap>,
    pub label: String,
    /// 发送时是否走 QQ 的表情通道。只看来源，不看图片尺寸：文件选择器和小 GIF
    /// 都是普通图片，贴图库与复制来的表情图才按表情发送。
    pub as_sticker: bool,
}

const INVALID_IMAGE: &str = "图片损坏或格式不受支持";
const DRAFT_FULL: &str = "草稿原图和缩略图超过 128 MiB 内存预算，请减少图片或先压缩";

/// 只有预览预算不足可以降级。仍校验文件头和非零尺寸，不能把普通解码错误当成大图。
pub fn preview(bytes: &[u8], side: u16) -> Result<(u32, u32, Option<Bitmap>), &'static str> {
    let (width, height, image) = match viewer::decode_checked(bytes) {
        Ok(image) => {
            let (w, h) = (image.width(), image.height());
            let side = u32::from(side);
            let image = if w.max(h) > side {
                image.thumbnail(side, side)
            } else {
                image
            };
            (w, h, Some(image))
        }
        Err(DecodeFailure::Budget) => {
            let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|_| INVALID_IMAGE)?;
            let jpeg = reader.format() == Some(image::ImageFormat::Jpeg);
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(8 << 20);
            reader.limits(limits);
            let (w, h) = reader.into_dimensions().map_err(|_| INVALID_IMAGE)?;
            if w == 0 || h == 0 {
                return Err(INVALID_IMAGE);
            }
            let image = if jpeg {
                large_preview::jpeg(bytes, side)
            } else {
                None
            };
            (w, h, image)
        }
        Err(_) => return Err(INVALID_IMAGE),
    };
    let bitmap = image.and_then(|image| {
        let rgba = image.into_rgba8();
        Bitmap::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
    });
    Ok((width, height, bitmap))
}

impl Pending {
    fn memory_bytes(&self) -> usize {
        let preview = self.thumbnail.as_ref().map_or(0, |thumb| {
            let (width, height) = thumb.size();
            width as usize * height as usize * 4
        });
        self.bytes.len() + preview + std::mem::size_of::<Self>() + self.label.len()
    }

    /// 配额由批次追加路径统一检查，本函数默认创建普通图片，由调用方按来源设置表情标记。
    pub fn new(bytes: Arc<[u8]>) -> Result<Self, &'static str> {
        let (width, height, thumbnail) = preview(&bytes, 96)?;
        let label = format!(
            "{width} × {height}   ·   {} KiB",
            bytes.len().div_ceil(1024)
        );
        Ok(Self {
            bytes,
            thumbnail,
            label,
            as_sticker: false,
        })
    }
}

/// 单个草稿的未发送附件：图片与普通文件互斥，普通文件最多一个，图片共用草稿内存预算。
/// 图片保存在内存中供预览与重发；普通文件只记录路径、名称、大小和类型等元数据，实际读取与上传发生在发送阶段。
#[derive(Default)]
pub struct Attachments {
    pub images: Vec<Pending>,
    pub file: Option<crate::model::PendingFile>,
}

impl Attachments {
    pub fn is_empty(&self) -> bool {
        self.file.is_none() && self.images.is_empty()
    }

    /// 原子追加一批普通图片：已有普通文件、超出草稿内存预算或任一图片校验失败时，
    /// 整个批次不生效且原有附件保持不变；全部校验通过后才一起加入。
    pub fn append(
        &mut self,
        batch: impl ExactSizeIterator<Item = Result<Arc<[u8]>, &'static str>>,
    ) -> Result<(), &'static str> {
        self.append_marked(batch.map(|item| item.map(|bytes| (bytes, false))))
    }

    /// 随包演示图也是一批普通图片，复用正常预览、互斥和容量校验。
    pub fn append_demo_images(&mut self) -> Result<(), &'static str> {
        self.append(DEMO_IMAGES.into_iter().map(|bytes| Ok(Arc::from(bytes))))
    }

    /// 贴图库的图与普通图片共用草稿内存预算，单张发送时走表情通道。
    pub fn append_stickers(
        &mut self,
        batch: impl ExactSizeIterator<Item = Arc<[u8]>>,
    ) -> Result<(), &'static str> {
        self.append_marked(batch.map(|bytes| Ok((bytes, true))))
    }

    /// 复制已有消息：逐张沿用原图的表情属性（复制来的表情继续当表情发）。
    pub fn append_copies(
        &mut self,
        batch: impl ExactSizeIterator<Item = (Arc<[u8]>, bool)>,
    ) -> Result<(), &'static str> {
        self.append_marked(batch.map(Ok))
    }

    fn append_marked(
        &mut self,
        batch: impl ExactSizeIterator<Item = Queued>,
    ) -> Result<(), &'static str> {
        if self.file.is_some() {
            return Err("请先移除普通文件");
        }
        let mut size = self.images.iter().map(Pending::memory_bytes).sum::<usize>();
        let mut pending = Vec::new();
        for item in batch {
            let (bytes, as_sticker) = item?;
            if bytes.len() > MAX_DRAFT_IMAGE_BYTES.saturating_sub(size) {
                return Err(DRAFT_FULL);
            }
            let mut picture = Pending::new(bytes)?;
            // 大量小文件的缩略图可能比原文件大得多，同样计入草稿内存。
            size = size.saturating_add(picture.memory_bytes());
            if size > MAX_DRAFT_IMAGE_BYTES {
                return Err(DRAFT_FULL);
            }
            picture.as_sticker = as_sticker;
            pending.push(picture);
        }
        self.images.extend(pending);
        Ok(())
    }

    /// 发送失败后恢复草稿：沿用原图的表情属性，重试时仍按原通道发送。
    pub fn restore(&mut self, images: Vec<Picture>) -> bool {
        let batch: Vec<Queued> = images
            .into_iter()
            .map(|picture| {
                let as_sticker = picture.sticker;
                picture
                    .bytes
                    .filter(|_| picture.remote.is_none())
                    .map(|bytes| (bytes, as_sticker))
                    .ok_or("缺少原图")
            })
            .collect();
        self.append_marked(batch.into_iter()).is_ok()
    }

    /// 把已选择的路径装入附件表；`pictures` 为真时整批走图片追加，否则只接受单个普通文件。
    ///
    /// 普通文件要求当前没有图片或文件，经传输层校验来源后只保存元数据；`auto_detect_type` 决定按扩展名
    /// 猜测常见 MIME 还是使用通用二进制类型。任一步失败都不留下半批图片或未校验的文件。
    pub fn load(
        &mut self,
        paths: &[PathBuf],
        pictures: bool,
        auto_detect_type: bool,
    ) -> Result<(), &'static str> {
        self.load_with_limit(
            paths,
            pictures,
            auto_detect_type,
            crate::media::transfers::storage::CHAT_UPLOAD_LIMIT,
        )
    }

    /// 按用户配置的大小上限装载普通文件；图片仍使用独立的图片配额。
    pub fn load_with_limit(
        &mut self,
        paths: &[PathBuf],
        pictures: bool,
        auto_detect_type: bool,
        file_limit: u64,
    ) -> Result<(), &'static str> {
        if pictures {
            return self.append(paths.iter().map(|path| read_image(path)));
        }
        let [path] = paths else {
            return Err("普通文件仅支持单独添加");
        };
        if !self.is_empty() {
            return Err("请先移除当前附件");
        }
        let (name, size) =
            crate::media::transfers::storage::source_for_chat_with_limit(path, file_limit)?;
        let file_type = if auto_detect_type {
            guess_mime(path)
        } else {
            "application/octet-stream".into()
        };
        self.file = Some(crate::model::PendingFile {
            name: name.to_owned(),
            path: path.clone(),
            size,
            file_type,
        });
        Ok(())
    }

    fn load_selection(
        &mut self,
        paths: &[PathBuf],
        selection: Selection,
        auto_detect_type: bool,
        file_limit: u64,
    ) -> Result<(), &'static str> {
        let pictures = selection == Selection::Pictures
            || (selection == Selection::Auto && paths.iter().all(|path| is_picture(path)));
        self.load_with_limit(
            paths,
            pictures,
            selection == Selection::Auto && auto_detect_type,
            file_limit,
        )
    }

    /// 对话框结果按原会话寻址；拖入默认走自动判型，不弹出发送类型确认。
    pub fn incoming(
        &mut self,
        ui: &mut Ui<'_>,
        id: i64,
        auto_detect_type: bool,
        editing: bool,
        file_limit: u64,
    ) -> Option<Result<(), &'static str>> {
        for selection in [Selection::Pictures, Selection::Auto, Selection::File] {
            match ui.file_dialog_outcome(("composer", id, selection)) {
                Some(FileDialogOutcome::Chosen(paths)) => {
                    return Some(self.load_selection(
                        paths,
                        selection,
                        auto_detect_type,
                        file_limit,
                    ));
                }
                Some(FileDialogOutcome::Unavailable) => {
                    return Some(Err("无法打开文件选择器，可尝试拖入文件"));
                }
                _ => {}
            }
        }
        let paths = &ui.input().dropped;
        if !paths.is_empty() {
            // 编辑重发只允许补图；普通草稿则默认自动识别，避免从聊天记录拖图时
            // 误显示“选择发送类型”并把图片当成待确认的普通文件。
            let selection = if editing {
                Selection::Pictures
            } else {
                Selection::Auto
            };
            return Some(self.load_selection(paths, selection, auto_detect_type, file_limit));
        }
        None
    }
}

fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

fn guess_mime(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "txt" | "md" | "log" | "rs" | "ts" | "js" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        "7z" => "application/x-7z-compressed",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        // Bridge 将 audio/* 当成内嵌语音，不会从普通上传的 hash 取原文件。
        // 导入的音频目前保留为真正的普通文件；录音面板走独立语音通道。
        _ => "application/octet-stream",
    }
    .into()
}

fn read_image(path: &Path) -> Result<Arc<[u8]>, &'static str> {
    if !path.is_file() {
        return Err("请选择可用的图片文件");
    }
    let file = File::open(path).map_err(|_| "图片无法读取")?;
    // 先拒绝明显放不进草稿的大文件，再防止读取期间文件增长。
    if file
        .metadata()
        .is_ok_and(|m| m.len() > MAX_DRAFT_IMAGE_BYTES as u64)
    {
        return Err(DRAFT_FULL);
    }
    let mut bytes = Vec::new();
    file.take(MAX_DRAFT_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "图片无法读取")?;
    if bytes.len() > MAX_DRAFT_IMAGE_BYTES {
        return Err(DRAFT_FULL);
    }
    Ok(bytes.into())
}

/// 为指定房间发起原生选择对话框；结果不在此处装载，由该房间下一帧的 `incoming` 取回。
pub fn choose(ui: &mut Ui<'_>, id: i64, selection: Selection) {
    let dialog = match selection {
        Selection::Pictures => FileDialog::open_files()
            .title("添加图片")
            .filter("图片", EXTENSIONS),
        Selection::Auto => FileDialog::open_files().title("添加附件（自动识别类型）"),
        Selection::File => FileDialog::open_file().title("添加普通文件（最大 4 GiB）"),
    };
    ui.show_file_dialog(("composer", id, selection), dialog);
}
