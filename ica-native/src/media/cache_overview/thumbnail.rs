//! 单个缓存条目的受限图片预览，不走更新使用时间的聊天缓存入口。

use std::{
    io::{BufReader, Cursor, Read},
    path::Path,
};

use cpui::Bitmap;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use rusqlite::{OptionalExtension, params};

use super::{archive, cache, is_link, open_readonly, open_regular};

const SIDE: u32 = 72;
const MAX_ENCODED: u64 = 32 << 20;
const MAX_PIXELS: u64 = 8 << 20;

/// 读取指定行的首帧缩略图。原图必须指定该行的格式，以区分同键的不同文件。
/// 此入口可在工作线程使用，缺失、越界、超过预算或解码失败均返回 `None`。
#[must_use]
pub fn thumbnail(root: &Path, originals: bool, key: &str, format: Option<&str>) -> Option<Bitmap> {
    if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let dir = root.join("cache");
    if !plain_directory(root) || !plain_directory(&dir) {
        return None;
    }
    let bytes = if originals {
        let archive = dir.join(archive::DIRECTORY);
        if !plain_directory(&archive) {
            return None;
        }
        if format == Some("JPEG") {
            // 原图可达两亿像素，缩放后才分配输出，文件本身也不整体读入。
            let file = open_regular(&archive.join(format!("{key}.jpg")))?;
            let len = file.metadata().ok()?.len();
            if !(1..=64 << 20).contains(&len) {
                return None;
            }
            let image = crate::media::large_preview::jpeg_with_limit(
                BufReader::new(file.take(len)),
                SIDE as u16,
                204_000_000,
            )?;
            return bitmap(image);
        }
        read_original(&archive, key, format?)?
    } else {
        read_database(&dir.join(cache::DB_FILE), key)?
    };
    let mut reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(96 << 20);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if !(1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height))) {
        drop(decoder);
        return match image::guess_format(&bytes).ok()? {
            image::ImageFormat::Png => png_preview(&bytes),
            image::ImageFormat::Jpeg => bitmap(crate::media::large_preview::jpeg(
                bytes.as_slice(),
                SIDE as u16,
            )?),
            _ => None,
        };
    }
    // 静态解码接口只输出首帧。不要收集动画帧。
    bitmap(DynamicImage::from_decoder(decoder).ok()?)
}

fn bitmap(image: DynamicImage) -> Option<Bitmap> {
    let (width, height) = (image.width(), image.height());
    let pixels = if width.max(height) > SIDE {
        image.thumbnail(SIDE, SIDE)
    } else {
        image
    }
    .into_rgba8();
    Bitmap::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())
}

fn plain_directory(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|meta| meta.is_dir() && !is_link(&meta))
}

fn read_original(dir: &Path, key: &str, format: &str) -> Option<Vec<u8>> {
    let ext = match format {
        "PNG" => "png",
        "WebP" => "webp",
        "GIF" => "gif",
        _ => return None,
    };
    let file = open_regular(&dir.join(format!("{key}.{ext}")))?;
    let size = file.metadata().ok()?.len();
    if !(1..=MAX_ENCODED).contains(&size) {
        return None;
    }
    let mut bytes = Vec::with_capacity(size as usize);
    let read = file.take(size + 1).read_to_end(&mut bytes).ok()?;
    (read as u64 == size).then_some(bytes)
}

fn read_database(path: &Path, key: &str) -> Option<Vec<u8>> {
    let mut decoded_key: cache::Key = [0; 32];
    hex::decode_to_slice(key, &mut decoded_key).ok()?;
    open_readonly(path)?
        .query_row(
            "SELECT bytes FROM image WHERE key = ?1 AND length(bytes) BETWEEN 1 AND ?2",
            params![decoded_key.as_slice(), MAX_ENCODED as i64],
            |row| row.get(0),
        )
        .optional()
        .ok()?
}

/// 大尺寸静态 PNG 只保留当前扫描行，按输出像素中心取样。交错和动画帧不能按行直取。
fn png_preview(bytes: &[u8]) -> Option<Bitmap> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: 8 << 20 });
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_ignore_text_chunk(true);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    let (source_width, source_height) = (info.width, info.height);
    if info.interlaced
        || info.animation_control.is_some()
        || source_width.max(source_height) > 16_384
        || u64::from(source_width) * u64::from(source_height) > 100_000_000
    {
        return None;
    }
    let channels = reader.output_color_type().0.samples();
    let width = (source_width * SIDE / source_width.max(source_height)).max(1);
    let height = (source_height * SIDE / source_width.max(source_height)).max(1);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    let center = |i: u32, src: u32, dst: u32| (2 * i + 1) * src / (2 * dst);
    let mut line = 0;
    for y in 0..height {
        let target = center(y, source_height, height);
        while line < target {
            reader.next_row().ok()??;
            line += 1;
        }
        let row = reader.next_row().ok()??;
        line += 1;
        for x in 0..width {
            let start = center(x, source_width, width) as usize * channels;
            let rgba = match *row.data().get(start..start + channels)? {
                [red, green, blue, alpha] => [red, green, blue, alpha],
                [red, green, blue] => [red, green, blue, 255],
                [gray, alpha] => [gray, gray, gray, alpha],
                [gray] => [gray, gray, gray, 255],
                _ => return None,
            };
            pixels.extend_from_slice(&rgba);
        }
    }
    Bitmap::from_rgba(width, height, pixels)
}
