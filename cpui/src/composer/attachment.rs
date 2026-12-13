//! 将一次选择或拖入视作一个批次；任意一张失败时保留原草稿，不隐式发送部分图片。
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::model::{MAX_IMAGE_BYTES, MAX_IMAGES, MAX_TOTAL_BYTES, Picture};
use crate::viewer::decode;
use cpui::{Bitmap, FileDialog, FileDialogOutcome, Ui};

const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

pub struct Pending {
    pub bytes: Arc<[u8]>,
    pub thumbnail: Bitmap,
    pub label: String,
}

impl Pending {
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
        })
    }
}

#[derive(Default)]
pub struct Attachments {
    pub images: Vec<Pending>,
    // 离线演示文件只记录名称，不读取内容，不与图片混发。
    pub file: Option<String>,
}

impl Attachments {
    pub fn is_empty(&self) -> bool {
        self.file.is_none() && self.images.is_empty()
    }

    pub fn append(
        &mut self,
        batch: impl ExactSizeIterator<Item = Result<Arc<[u8]>, &'static str>>,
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
            let bytes = item?;
            if bytes.len() > MAX_IMAGE_BYTES {
                return Err("单张图片不能超过 16 MiB");
            }
            size += bytes.len();
            if size > MAX_TOTAL_BYTES {
                return Err("图片合计不能超过 32 MiB");
            }
            pending.push(Pending::new(bytes)?);
        }
        self.images.extend(pending);
        Ok(())
    }

    pub fn restore(&mut self, images: Vec<Picture>) -> bool {
        self.append(
            images
                .into_iter()
                .map(|p| p.bytes.filter(|_| p.remote.is_none()).ok_or("缺少原图")),
        )
        .is_ok()
    }

    fn load(
        &mut self,
        paths: &[PathBuf],
        pictures: bool,
        offline: bool,
    ) -> Result<(), &'static str> {
        if pictures {
            return self.append(paths.iter().map(|path| read_image(path)));
        }
        if !offline {
            return Err("当前连接仅支持图片附件");
        }
        let [path] = paths else {
            return Err("普通文件仅支持单独添加");
        };
        if !self.is_empty() {
            return Err("请先移除当前附件");
        }
        if !path.is_file() {
            return Err("请选择一个可用文件");
        }
        let name = path.file_name().ok_or("无法读取文件名")?;
        self.file = Some(name.to_string_lossy().into_owned());
        Ok(())
    }

    pub fn incoming(
        &mut self,
        ui: &Ui<'_>,
        id: i64,
        offline: bool,
    ) -> Option<Result<(), &'static str>> {
        // 对话框按原会话寻址，切房后绝不把附件加到另一个会话。
        for pictures in [true, false] {
            match ui.file_dialog_outcome(("composer", id, pictures)) {
                Some(FileDialogOutcome::Chosen(paths)) => {
                    return Some(self.load(paths, pictures, offline));
                }
                Some(FileDialogOutcome::Unavailable) => {
                    return Some(Err("无法打开文件选择器，可尝试拖入图片"));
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
        Some(self.load(paths, pictures, offline))
    }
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

pub fn choose(ui: &mut Ui<'_>, id: i64, picture: bool) {
    let dialog = if picture {
        FileDialog::open_files()
            .title("添加图片")
            .filter("图片", EXTENSIONS)
    } else {
        FileDialog::open_file().title("添加文件（仅演示文件名）")
    };
    ui.show_file_dialog(("composer", id, picture), dialog);
}
