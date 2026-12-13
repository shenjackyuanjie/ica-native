//! 只响应本次选择、拖放或明确的粘贴意图。离线普通附件不读取文件内容。
use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::viewer::decode;
use cpui::{Bitmap, FileDialog, FileDialogOutcome, Ui};

const MAX_BYTES: usize = 16 * 1024 * 1024;
const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

pub enum Attachment {
    Picture {
        bytes: Vec<u8>,
        preview: Bitmap,
        label: String,
    },
    File(String),
}

impl Attachment {
    pub fn picture(bytes: Vec<u8>) -> Result<Self, &'static str> {
        if bytes.len() > MAX_BYTES {
            return Err("图片不能超过 16 MiB");
        }
        let image = decode(&bytes).ok_or("图片损坏、尺寸过大或格式不受支持")?;
        let label = format!(
            "图片   {} × {}   ·   {} KiB",
            image.width(),
            image.height(),
            bytes.len().div_ceil(1024)
        );
        let thumb = image.thumbnail(96, 96).into_rgba8();
        let preview = Bitmap::from_rgba(thumb.width(), thumb.height(), thumb.into_raw())
            .ok_or("无法生成图片预览")?;
        Ok(Self::Picture {
            bytes,
            preview,
            label,
        })
    }

    fn load(path: &Path, picture: bool, offline: bool) -> Result<Self, &'static str> {
        if !path.is_file() {
            return Err("请选择一个可用文件");
        }
        if !picture {
            if !offline {
                return Err("当前连接仅支持图片附件");
            }
            let name = path.file_name().ok_or("无法读取文件名")?;
            return Ok(Self::File(name.to_string_lossy().into_owned()));
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| "图片无法读取")?;
        Self::picture(bytes)
    }
}

pub fn choose(ui: &mut Ui<'_>, id: i64, picture: bool) {
    let dialog = FileDialog::open_file();
    let dialog = if picture {
        dialog.title("添加图片").filter("图片", EXTENSIONS)
    } else {
        dialog.title("添加文件（仅演示文件名）")
    };
    ui.show_file_dialog(("composer", id, picture), dialog);
}

pub fn incoming(ui: &Ui<'_>, id: i64, offline: bool) -> Option<Result<Attachment, &'static str>> {
    // 结果用原会话标识寻址，切换房间后绝不把附件加到另一个会话。
    for picture in [true, false] {
        match ui.file_dialog_outcome(("composer", id, picture)) {
            Some(FileDialogOutcome::Chosen([path])) => {
                return Some(Attachment::load(path, picture, offline));
            }
            Some(FileDialogOutcome::Unavailable) => {
                return Some(Err("无法打开文件选择器，可尝试拖入图片"));
            }
            _ => {}
        }
    }
    match ui.input().dropped.as_slice() {
        [] => None,
        [path] => {
            let picture = path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| EXTENSIONS.iter().any(|&e| e.eq_ignore_ascii_case(ext)));
            Some(Attachment::load(path, picture, offline))
        }
        _ => Some(Err("一次只能添加一个附件")),
    }
}
