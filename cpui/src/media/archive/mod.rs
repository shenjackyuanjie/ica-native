//! 大图原图专用磁盘缓存；不记录账号、会话、URL 明文，不占用缩略图或 SQLite 缓存。

#[cfg(test)]
mod tests;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use sha2::{Digest, Sha256};

use super::original_save::stream::Staged;

pub const LARGE_BYTES: u64 = 16 << 20;
const CAPACITY: u64 = 2 << 30;
const ENTRIES: usize = 32;
pub struct Guard {
    pub directory: PathBuf,
    _lock: fs::File,
}

impl Guard {
    pub fn open(directory: PathBuf) -> Option<Self> {
        fs::create_dir_all(&directory).ok()?;
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(".quota-lock"))
            .ok()?;
        lock.try_lock().ok()?;
        // 只有持有仓库独占锁时才能清理由崩溃留下的临时文件。
        for entry in fs::read_dir(&directory).ok()? {
            let entry = entry.ok()?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(".ica-original-")
                && entry.file_type().ok()?.is_file()
            {
                fs::remove_file(entry.path()).ok()?;
            }
        }
        Some(Self {
            directory,
            _lock: lock,
        })
    }
}

pub fn folder() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(
        ica_config::paths::DataPaths::current()
            .root()?
            .join("cache")
            .join("large-originals"),
    )
}

pub fn key(uid: i64, room: i64, url: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(uid.to_le_bytes());
    digest.update(room.to_le_bytes());
    digest.update(url.as_bytes());
    hex::encode(digest.finalize())
}

fn managed(path: &Path) -> bool {
    path.file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
        && matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("png" | "jpg" | "webp" | "gif")
        )
}

pub fn find(directory: &Path, key: &str, limit: u64) -> Option<PathBuf> {
    ["png", "jpg", "webp", "gif"].into_iter().find_map(|ext| {
        let path = directory.join(format!("{key}.{ext}"));
        let meta = path.symlink_metadata().ok()?;
        (meta.is_file() && (1..=limit).contains(&meta.len())).then_some(path)
    })
}

pub fn publish(staged: Staged, key: &str, guard: &Guard) -> Option<()> {
    let destination = guard
        .directory
        .join(format!("{key}.{}", staged.extension()));
    staged.persist(destination).ok()
}

pub fn reserve(guard: &Guard, bytes: u64) -> Option<()> {
    make_room(&guard.directory, bytes, CAPACITY, ENTRIES)
}

fn make_room(directory: &Path, bytes: u64, capacity: u64, entries: usize) -> Option<()> {
    let remaining = capacity.checked_sub(bytes)?;
    let mut files = Vec::new();
    for entry in fs::read_dir(directory).ok()? {
        let path = entry.ok()?.path();
        if managed(&path) {
            let meta = path.symlink_metadata().ok()?;
            if meta.is_file() {
                files.push((meta.modified().ok(), path, meta.len()));
            }
        }
    }
    files.sort_unstable();
    let mut total = files
        .iter()
        .fold(0u64, |total, (_, _, len)| total.saturating_add(*len));
    let mut count = files.len();
    for (_, path, size) in files {
        if total <= remaining && count < entries {
            break;
        }
        fs::remove_file(path).ok()?;
        total -= size;
        count -= 1;
    }
    (total <= remaining && count < entries).then_some(())
}

/// 先用真实文件长度、随后用有界读取限制压缩输入。仅对解码预算内的静态图降采样。
pub fn preview(file: &Path, limit: u64) -> Option<Arc<[u8]>> {
    let bytes = read_bounded(file, limit.min(super::CHAT_IMAGE_BUFFER_BYTES as u64))?;
    let source = std::io::Cursor::new(&bytes);
    let mut header_limits = image::Limits::default();
    header_limits.max_alloc = Some(8 << 20);
    header_limits.max_image_width = Some(16_384);
    header_limits.max_image_height = Some(16_384);
    let still = match image::guess_format(&bytes).ok()? {
        image::ImageFormat::Jpeg => true,
        image::ImageFormat::Png => {
            !image::codecs::png::PngDecoder::with_limits(source, header_limits)
                .ok()?
                .is_apng()
                .ok()?
        }
        // 不为检查动图预先构造 WebP 解码器：VP8X 的动画标志在固定头部。
        image::ImageFormat::WebP => match bytes.get(12..16) {
            Some(b"VP8 " | b"VP8L") => true,
            Some(b"VP8X") => bytes.get(20).is_some_and(|flags| flags & 2 == 0),
            _ => false,
        },
        _ => false,
    };
    if !still {
        return None;
    }
    let decoded = super::viewer::decode(&bytes)?;
    let mut encoded = std::io::Cursor::new(Vec::new());
    decoded
        .thumbnail(720, 720)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .ok()?;
    Some(encoded.into_inner().into())
}

pub fn read_bounded(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || !(1..=limit).contains(&meta.len()) {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut result = vec![0; usize::try_from(meta.len()).ok()?];
    file.read_exact(&mut result).ok()?;
    (file.read(&mut [0]).ok()? == 0).then_some(result)
}
