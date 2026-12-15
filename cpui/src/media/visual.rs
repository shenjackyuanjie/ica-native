//! 对齐 Icalingua++ imageVisualKind：优先使用协议标记，尺寸只用于 GIF/WebP 兜底。
//! 只读取已有元数据和本地文件头，分类不触发网络请求。

use crate::ica::types::files::MessageFile;
use serde_json::Value;
use std::io::Cursor;

pub fn local_sticker(bytes: &[u8]) -> bool {
    let Ok(format @ (image::ImageFormat::Gif | image::ImageFormat::WebP)) =
        image::guess_format(bytes)
    else {
        return false;
    };
    let size = image::ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .ok()
        .map(|(w, h)| w.max(h));
    small_animation(
        format == image::ImageFormat::Gif,
        format == image::ImageFormat::WebP,
        size,
    )
}

fn small_animation(gif: bool, webp: bool, side: Option<u32>) -> bool {
    (gif && side.is_none_or(|n| n <= 640)) || (webp && side.is_some_and(|n| n <= 512))
}

pub fn sticker(file: &MessageFile) -> bool {
    let url = file.url.trim();
    if url.is_empty() {
        return false;
    }
    if file.is_face == Some(true) || file.asface == Some(true) || file.sub_type {
        return true;
    }
    if !url.starts_with("data:") {
        let lower = url.to_ascii_lowercase();
        if [
            "vip.qq.com/club/item/",
            "imgcache.qq.com/club/item/",
            "/club/item/parcel/",
            "p.qpic.cn/qqshow/",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
        {
            return true;
        }
    }
    let side = file
        .width
        .zip(file.height)
        .filter(|&(w, h)| w > 0 && h > 0)
        .map(|(w, h)| w.max(h));
    let mime = &file.file_type;
    let gif = mime.eq_ignore_ascii_case("image/gif")
        || file
            .name
            .as_deref()
            .is_some_and(|name| name.to_ascii_lowercase().ends_with(".gif"));
    small_animation(gif, mime.eq_ignore_ascii_case("image/webp"), side)
}

/// 与消息解码顺序一致：files 在前，旧版 file 在后，非图片不消耗图片槽。
pub fn stickers(raw: &Value) -> impl Iterator<Item = bool> + '_ {
    raw["files"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(raw.get("file"))
        .filter(|file| {
            file["type"].as_str().is_some_and(|kind| {
                let kind = kind.to_ascii_lowercase();
                kind == "image" || kind.starts_with("image/")
            })
        })
        .filter_map(|file| <MessageFile as serde::Deserialize>::deserialize(file).ok())
        .map(|file| sticker(&file))
}
