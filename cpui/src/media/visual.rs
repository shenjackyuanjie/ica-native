//! 对齐 Icalingua++ imageVisualKind：优先使用协议标记，尺寸只用于 GIF/WebP 兜底。
//! 只读取已有元数据和本地文件头，分类不触发网络请求。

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

fn marked(value: &Value, flag: &str) -> bool {
    value.as_u64() == Some(1)
        || value.as_str().is_some_and(|s| {
            let s = s.trim();
            s == "1" || s.eq_ignore_ascii_case(flag)
        })
}

fn sticker(file: &Value) -> bool {
    let url = file["url"].as_str().unwrap_or_default().trim();
    if url.is_empty() {
        return false;
    }
    if ["isFace", "asface"]
        .iter()
        .any(|&key| file[key] == true || marked(&file[key], "true"))
        || ["sub_type", "subType"]
            .iter()
            .any(|&key| marked(&file[key], "sticker"))
    {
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
    let dimension = |key: &str| {
        file[key]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
    };
    let side = dimension("width")
        .zip(dimension("height"))
        .map(|(w, h)| w.max(h));
    let mime = file["type"].as_str().unwrap_or_default();
    let gif = mime.eq_ignore_ascii_case("image/gif")
        || file["name"]
            .as_str()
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
        .map(sticker)
}
