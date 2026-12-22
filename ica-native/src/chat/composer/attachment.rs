//! 将一次选择或拖入视作一个批次；任意一张失败时保留原草稿，不隐式发送部分图片。
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::media::viewer::decode;
use crate::model::{MAX_IMAGE_BYTES, MAX_IMAGES, MAX_TOTAL_BYTES, Picture};
use cpui::{Bitmap, FileDialog, FileDialogOutcome, Ui};

const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
const DEMO_IMAGES: [&[u8]; 3] = [
    include_bytes!("../../app/demo/city.png"),
    include_bytes!("../../app/demo/lake.png"),
    include_bytes!("../../app/demo/summit.png"),
];

/// 待入队的一张图：编码数据，以及发送时是否按表情走 QQ 的 as_sticker 通道。
pub type Queued = Result<(Arc<[u8]>, bool), &'static str>;

/// 已通过解码校验、等待发送的一张内存图片；缩略图只用于输入区预览，发送层从原始编码字节准备副本。
/// `as_sticker` 由入口来源决定，不根据格式或尺寸猜测，恢复时也不能丢失该语义。
pub struct Pending {
    pub bytes: Arc<[u8]>,
    pub thumbnail: Bitmap,
    pub label: String,
    /// 发送时是否走 QQ 的表情通道。只看来源，不看图片尺寸：文件选择器和小 GIF
    /// 都是普通图片，贴图库与复制来的表情图才按表情发送。
    pub as_sticker: bool,
}

impl Pending {
    /// 解码图片并生成适配 96×96 容器的等比预览和尺寸标签；解码失败时不产生附件。
    /// 配额由批次追加路径统一检查，本函数默认创建普通图片，由调用方按来源设置表情标记。
    pub fn new(bytes: Arc<[u8]>) -> Result<Self, &'static str> {
        let image = decode(&bytes).ok_or("图片损坏、尺寸过大或格式不受支持")?;
        let label = format!(
            "{} × {}   ·   {} KiB",
            image.width(),
            image.height(),
            bytes.len().div_ceil(1024)
        );
        let thumb = image.thumbnail(96, 96).into_rgba8();
        let thumbnail = Bitmap::from_rgba(thumb.width(), thumb.height(), thumb.into_raw())
            .ok_or("无法生成图片预览")?;
        Ok(Self {
            bytes,
            thumbnail,
            label,
            as_sticker: false,
        })
    }
}

/// 单个草稿的未发送附件：图片与普通文件互斥，普通文件最多一个，图片受数量、单张和总量上限约束。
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

    /// 原子追加一批普通图片：已有普通文件、超出 9 张、单张 16 MiB 或合计 32 MiB，或任一图片损坏时，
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

    /// 贴图库的图：与普通图片共用同一套数量与容量限制，只是发送时走表情通道。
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
        if batch.len() + self.images.len() > MAX_IMAGES {
            return Err("一条消息最多添加 9 张图片");
        }
        let mut size = self.images.iter().map(|p| p.bytes.len()).sum::<usize>();
        let mut pending = Vec::with_capacity(batch.len());
        for item in batch {
            let (bytes, as_sticker) = item?;
            if bytes.len() > MAX_IMAGE_BYTES {
                return Err("单张图片不能超过 16 MiB");
            }
            size += bytes.len();
            if size > MAX_TOTAL_BYTES {
                return Err("图片合计不能超过 32 MiB");
            }
            let mut picture = Pending::new(bytes)?;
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
        _offline: bool,
        auto_detect_type: bool,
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
        let (name, size) = crate::media::transfers::storage::source(path)?;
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

    /// 收取当前会话的文件对话框结果或拖入路径，并交给 [`Attachments::load`] 校验。
    ///
    /// 对话框键带房间本地 ID，切房后不会把返回结果装进另一个会话。拖入项全部是受支持图片扩展名时
    /// 按图片批次处理，否则按普通文件处理（多文件或混有图片会因单文件限制失败）。无输入返回 `None`。
    pub fn incoming(
        &mut self,
        ui: &Ui<'_>,
        id: i64,
        offline: bool,
        auto_detect_type: bool,
    ) -> Option<Result<(), &'static str>> {
        // 对话框按原会话寻址，切房后绝不把附件加到另一个会话。
        for pictures in [true, false] {
            match ui.file_dialog_outcome(("composer", id, pictures)) {
                Some(FileDialogOutcome::Chosen(paths)) => {
                    return Some(self.load(paths, pictures, offline, auto_detect_type));
                }
                Some(FileDialogOutcome::Unavailable) => {
                    return Some(Err("无法打开文件选择器，可尝试拖入文件"));
                }
                _ => {}
            }
        }
        let paths = &ui.input().dropped;
        if paths.is_empty() {
            return None;
        }
        let pictures = paths.iter().all(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
        });
        Some(self.load(paths, pictures, offline, auto_detect_type))
    }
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
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
    .into()
}

fn read_image(path: &Path) -> Result<Arc<[u8]>, &'static str> {
    if !path.is_file() {
        return Err("请选择可用的图片文件");
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| {
            file.take(MAX_IMAGE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| "图片无法读取")?;
    Ok(bytes.into())
}

/// 为指定房间发起原生选择对话框；结果不在此处装载，由该房间下一帧的 `incoming` 取回。
/// 图片模式允许多选并使用图片过滤，普通文件模式只选一个。
pub fn choose(ui: &mut Ui<'_>, id: i64, picture: bool) {
    let dialog = if picture {
        FileDialog::open_files()
            .title("添加图片")
            .filter("图片", EXTENSIONS)
    } else {
        FileDialog::open_file().title("添加文件（最大 64 MiB）")
    };
    ui.show_file_dialog(("composer", id, picture), dialog);
}
