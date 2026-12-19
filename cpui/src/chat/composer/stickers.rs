//! 本地贴图库、分类目录、在线表情搜索、漫游表情与 Bridge 双向同步（C17, C18, C19, G15）。
//!
//! 这里只留共享状态与目录扫描：`StickerHub` 的字段、`ensure_loaded`/`reload`，以及各子模块
//! 共用的路径、缩略图与文件判定。本地库的增删移动在 `library`，Bridge 同步在 `sync`，
//! 两个面板在 `view`。

mod library;
mod sync;
mod view;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use cpui::Bitmap;
use sha2::{Digest, Sha256};

use crate::model::MAX_IMAGE_BYTES;
use crate::preferences::StickerSort;

pub use sync::on_event;
pub use view::{
    grid_metrics, handle_import_dialog, image_tile, show_local_stickers, show_roaming_or_online,
    trigger_import,
};

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

#[derive(Clone)]
pub struct LocalSticker {
    pub rel_path: String,
    pub category: String,
    pub name: String,
    pub full_path: PathBuf,
    pub sha256: String,
    /// 导入或替换该文件的修改时间；加载时读一次，仅供倒序显示。
    pub modified: Option<std::time::SystemTime>,
    pub thumb: Option<Bitmap>,
}

#[derive(Clone)]
pub struct RemoteSticker {
    pub url: String,
    pub thumb_url: String,
    pub bytes: Option<Arc<[u8]>>,
    pub thumb: Option<Bitmap>,
    pub loading: bool,
}

pub type StickerDownloadResult = (String, Result<Arc<[u8]>, String>);

#[derive(Default)]
pub struct StickerHub {
    pub loaded: bool,
    pub dir: Option<PathBuf>,
    pub categories: Vec<String>,
    pub selected_category: String,
    /// 本地贴图排序；由偏好每帧写入，选择器只读，不改动 locals 本身。
    pub sticker_sort: StickerSort,
    pub new_category: String,
    pub creating_category: bool,
    pub locals: Vec<LocalSticker>,
    pub importing: bool,
    pub notice: Option<String>,

    // C18: 漫游表情
    pub roaming_loading: bool,
    pub roaming: Vec<RemoteSticker>,

    // C19: 在线搜索
    pub online_query: String,
    pub online_cursor: String,
    pub online_next_cursor: String,
    pub online_loading: bool,
    pub online_results: Vec<RemoteSticker>,

    // 下载远程贴图结果通道
    dl_tx: Option<mpsc::Sender<StickerDownloadResult>>,
    dl_rx: Option<mpsc::Receiver<StickerDownloadResult>>,

    // G15: Bridge 同步状态
    pub sync_supported: bool,
    pub sync_busy: bool,
    pub sync_token: Option<String>,
    pub sync_account: Option<usize>,
    sync_rx: Option<mpsc::Receiver<Result<String, String>>>,
}

/// 本地贴图的唯一根目录：统一数据根下的 `stickers/`；旧 `ICA_CPUI_STICKERS_DIR` 仍可直接覆盖。
pub fn stickers_dir() -> Option<PathBuf> {
    ica_config::paths::DataPaths::current()
        .stickers_dir()
        .map(Path::to_path_buf)
}

pub fn valid_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.starts_with('.')
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg
            .chars()
            .any(|c| c.is_control() || "<>:\"|?*".contains(c))
}

pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|ext| ext.eq_ignore_ascii_case(e)))
}

/// 修改时间只反映文件本身；读不到就用 None，排序时自然落到末尾。
fn modified_at(entry: &fs::DirEntry) -> Option<std::time::SystemTime> {
    entry.metadata().ok().and_then(|meta| meta.modified().ok())
}

pub fn make_thumb(bytes: &[u8]) -> Option<Bitmap> {
    let img = crate::media::viewer::decode(bytes)?;
    let thumb = img.thumbnail(160, 160).into_rgba8();
    Bitmap::from_rgba(thumb.width(), thumb.height(), thumb.into_raw())
}

impl StickerHub {
    pub fn current_dir(&self) -> Option<PathBuf> {
        let root = self.dir.clone().or_else(stickers_dir)?;
        Some(if self.selected_category.is_empty() {
            root
        } else {
            root.join(&self.selected_category)
        })
    }

    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.reload();
    }

    pub fn reload(&mut self) {
        self.loaded = true;
        self.locals.clear();
        self.categories.clear();
        // 测试或调用方显式注入目录时沿用，不回落去扫描真实用户贴图目录。
        let Some(root) = self.dir.clone().or_else(stickers_dir) else {
            return;
        };
        self.dir = Some(root.clone());
        let _ = fs::create_dir_all(&root);
        let Ok(entries) = fs::read_dir(&root) else {
            return;
        };
        let mut cats = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !valid_segment(&name) {
                continue;
            }
            if path.is_dir() {
                cats.push(name.clone());
                if let Ok(sub) = fs::read_dir(&path) {
                    for item in sub.flatten() {
                        let sp = item.path();
                        let sname = item.file_name().to_string_lossy().into_owned();
                        if sp.is_file()
                            && valid_segment(&sname)
                            && is_supported_image(&sp)
                            && let Ok(bytes) = fs::read(&sp)
                            && bytes.len() <= MAX_IMAGE_BYTES
                        {
                            let sha256 = hex::encode(Sha256::digest(&bytes));
                            self.locals.push(LocalSticker {
                                rel_path: format!("{name}/{sname}"),
                                category: name.clone(),
                                name: sname,
                                modified: modified_at(&item),
                                full_path: sp,
                                sha256,
                                thumb: make_thumb(&bytes),
                            });
                        }
                    }
                }
            } else if path.is_file()
                && is_supported_image(&path)
                && let Ok(bytes) = fs::read(&path)
                && bytes.len() <= MAX_IMAGE_BYTES
            {
                let sha256 = hex::encode(Sha256::digest(&bytes));
                self.locals.push(LocalSticker {
                    rel_path: name.clone(),
                    category: String::new(),
                    name,
                    modified: modified_at(&entry),
                    full_path: path,
                    sha256,
                    thumb: make_thumb(&bytes),
                });
            }
        }
        cats.sort();
        self.categories = cats;
        self.locals.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    }
}
