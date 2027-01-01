//! 大图缩略预览：使用磁盘原图，优先在 JPEG 解码时缩小。

#[cfg(test)]
#[path = "tests/large_preview.rs"]
mod tests;

use image::{DynamicImage, GrayImage, ImageFormat, RgbImage, metadata::Orientation};
use jpeg_decoder::{CodingProcess, Decoder, PixelFormat};
use std::{
    fs::File,
    io::{BufReader, Cursor, Read},
    path::Path,
    sync::Arc,
};

pub const MAX_BYTES: u64 = 128 << 20;
const PREVIEW_SIDE: u16 = 720;

pub fn decode(path: &Path, extension: &str) -> Option<Arc<[u8]>> {
    if extension != "jpg" {
        return super::archive::preview(path, MAX_BYTES);
    }
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_BYTES {
        return None;
    }
    let image = jpeg(BufReader::new(file), PREVIEW_SIDE)?;
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner().into())
}

/// 在 JPEG 解码时缩小，磁盘大图和发送草稿均不必为缩略图分配原尺寸像素。
pub fn jpeg(input: impl Read, side: u16) -> Option<DynamicImage> {
    jpeg_with_limit(input, side, 100_000_000)
}

/// 只有顺序 JPEG 可以放宽原始像素限制；渐进系数和缩放后输出仍受原预算约束。
pub fn jpeg_with_limit(
    input: impl Read,
    side: u16,
    sequential_pixels: u64,
) -> Option<DynamicImage> {
    let mut decoder = Decoder::new(input);
    decoder.set_max_decoding_buffer_size(12 << 20);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    let long = info.width.max(info.height);
    let pixels = u64::from(info.width) * u64::from(info.height);
    // 渐进 JPEG 即使缩小输出仍要保留原分辨率系数，另设更低的像素预算。
    let limit = match info.coding_process {
        CodingProcess::DctSequential => sequential_pixels,
        CodingProcess::DctProgressive => 8_000_000,
        CodingProcess::Lossless => return None,
    };
    if !(1..=16_384).contains(&long) || !(1..=limit).contains(&pixels) {
        return None;
    }
    let scaled = |dimension: u16| {
        (u32::from(dimension) * u32::from(side.min(long)) / u32::from(long)).max(1) as u16
    };
    let (width, height) = decoder
        .scale(scaled(info.width), scaled(info.height))
        .ok()?;
    let pixels = decoder.decode().ok()?;
    let mut image = match decoder.info()?.pixel_format {
        PixelFormat::L8 => {
            DynamicImage::ImageLuma8(GrayImage::from_raw(width.into(), height.into(), pixels)?)
        }
        PixelFormat::RGB24 => {
            DynamicImage::ImageRgb8(RgbImage::from_raw(width.into(), height.into(), pixels)?)
        }
        _ => return None,
    };
    if let Some(orientation) = decoder.exif_data().and_then(Orientation::from_exif_chunk) {
        image.apply_orientation(orientation);
    }
    let side = u32::from(side);
    Some(image.thumbnail(side, side))
}
