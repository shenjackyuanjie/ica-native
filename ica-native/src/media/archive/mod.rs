//! 大图原图专用磁盘缓存；不记录账号、会话、URL 明文，不占用缩略图或 SQLite 缓存。

#[cfg(test)]
mod tests;

use std::{
    fs,
    fs::TryLockError,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, SemaphorePermit};

use super::original_save::stream::Staged;

pub const LARGE_BYTES: u64 = 16 << 20;
pub const DIRECTORY: &str = "large-originals";
const CAPACITY: u64 = 2 << 30;
const ENTRIES: usize = 32;
static WRITER: Semaphore = Semaphore::const_new(1);

#[derive(Debug)]
pub enum Failure {
    Busy,
    Disk {
        stage: &'static str,
        kind: io::ErrorKind,
    },
    Quota,
    Worker,
}

impl Failure {
    fn disk(stage: &'static str, error: &io::Error) -> Self {
        Self::Disk {
            stage,
            kind: error.kind(),
        }
    }

    pub fn log(&self) {
        match self {
            Self::Busy => tracing::debug!(
                stage = "取锁",
                reason = "其他进程占用",
                "大图原图磁盘缓存暂忙"
            ),
            Self::Disk { stage, kind } => {
                tracing::warn!(stage, reason = "磁盘操作失败", error_kind = ?kind, "大图原图缓存失败");
            }
            Self::Quota => tracing::debug!(
                stage = "预留配额",
                reason = "超过仓库容量",
                "大图原图未写缓存"
            ),
            Self::Worker => tracing::warn!(
                stage = "准备缓存",
                reason = "后台任务中断",
                "大图原图缓存失败"
            ),
        }
    }
}

pub struct Guard {
    pub directory: PathBuf,
    _lock: fs::File,
    _writer: Option<SemaphorePermit<'static>>,
}

impl Guard {
    /// 同进程原图写入串行；跨进程仍使用文件锁，短暂竞争有限重试，不再发第二次 HTTP 请求。
    /// 进程内等待沿用加载任务的总截止时间，许可随临时文件保留到发布或取消。
    pub async fn acquire(directory: PathBuf) -> Result<Self, Failure> {
        let writer = WRITER.acquire().await.map_err(|_| Failure::Worker)?;
        for attempt in 0..=3 {
            let directory = directory.clone();
            match tokio::task::spawn_blocking(move || Self::open(directory)).await {
                Ok(Ok(guard)) => {
                    return Ok(Self {
                        _writer: Some(writer),
                        ..guard
                    });
                }
                Ok(Err(Failure::Busy)) if attempt < 3 => {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                Ok(Err(error)) => return Err(error),
                Err(_) => return Err(Failure::Worker),
            }
        }
        Err(Failure::Busy)
    }

    pub fn open(directory: PathBuf) -> Result<Self, Failure> {
        fs::create_dir_all(&directory).map_err(|error| Failure::disk("建立目录", &error))?;
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(".quota-lock"))
            .map_err(|error| Failure::disk("打开锁文件", &error))?;
        lock.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => Failure::Busy,
            TryLockError::Error(error) => Failure::disk("取锁", &error),
        })?;
        // 只有持有仓库独占锁时才能清理由崩溃留下的临时文件。
        let cleanup = |error| Failure::disk("清理残留临时文件", &error);
        for entry in fs::read_dir(&directory).map_err(cleanup)? {
            let entry = entry.map_err(cleanup)?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(".ica-original-")
                && entry.file_type().map_err(cleanup)?.is_file()
            {
                fs::remove_file(entry.path()).map_err(cleanup)?;
            }
        }
        Ok(Self {
            directory,
            _lock: lock,
            _writer: None,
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
            .join(DIRECTORY),
    )
}

pub fn key(uid: i64, room: i64, url: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(uid.to_le_bytes());
    digest.update(room.to_le_bytes());
    digest.update(url.as_bytes());
    hex::encode(digest.finalize())
}

pub fn managed_format(path: &Path) -> Option<&'static str> {
    if !path
        .file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return None;
    }
    match path.extension()?.to_str()? {
        "png" => Some("PNG"),
        "jpg" => Some("JPEG"),
        "webp" => Some("WebP"),
        "gif" => Some("GIF"),
        _ => None,
    }
}

pub fn find(directory: &Path, key: &str, limit: u64) -> Option<PathBuf> {
    ["png", "jpg", "webp", "gif"].into_iter().find_map(|ext| {
        let path = directory.join(format!("{key}.{ext}"));
        let meta = path.symlink_metadata().ok()?;
        (meta.is_file() && (1..=limit).contains(&meta.len())).then_some(path)
    })
}

pub fn publish(
    staged: Staged,
    key: &str,
    guard: &Guard,
) -> Result<(), super::original_save::Error> {
    let destination = guard
        .directory
        .join(format!("{key}.{}", staged.extension()));
    staged.persist(destination)
}

pub fn reserve(guard: &Guard, bytes: u64) -> Result<(), Failure> {
    make_room(&guard.directory, bytes, CAPACITY, ENTRIES)
}

fn make_room(directory: &Path, bytes: u64, capacity: u64, entries: usize) -> Result<(), Failure> {
    let remaining = capacity.checked_sub(bytes).ok_or(Failure::Quota)?;
    let scan = |error| Failure::disk("检查缓存配额", &error);
    let mut files = Vec::new();
    for entry in fs::read_dir(directory).map_err(scan)? {
        let path = entry.map_err(scan)?.path();
        if managed_format(&path).is_some() {
            let meta = path.symlink_metadata().map_err(scan)?;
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
        fs::remove_file(path).map_err(|error| Failure::disk("淘汰旧缓存", &error))?;
        total -= size;
        count -= 1;
    }
    if total <= remaining && count < entries {
        Ok(())
    } else {
        Err(Failure::Quota)
    }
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
