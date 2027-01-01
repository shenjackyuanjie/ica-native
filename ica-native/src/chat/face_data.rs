//! QQ 表情数据：ID 表、名称映射与 PNG/APNG 资源路径解析。
//!
//! 优先从可执行文件旁或开发源码目录的 `assets/face/` 加载。单文件发布版也内置同一套图像，
//! 无需另行复制资源目录。
//! 字节缓存由界面层按需持有，这里不重复保存整份资源。
//! `names` 子模块保留旧名称，并从 Electron 使用的协议库补齐可用名称。

mod names;
#[cfg(test)]
mod tests;

use names::FACE_NAMES;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::model::MAX_IMAGE_BYTES;

// 构建时按编号排序，将资源目录作为表情 ID 和内置内容的唯一来源。
include!(concat!(env!("OUT_DIR"), "/face_assets.rs"));

/// 按表情 ID 获取 APNG 文件路径：可执行文件旁的 `assets/face` 优先，
/// 开发态回退到清单目录（`ica-native/assets/face`）。两处都没有该文件时返回 `None`。
fn face_path(id: u16) -> Option<PathBuf> {
    let name = format!("{id:03}.apng");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    face_path_in(exe_dir.as_deref(), manifest, &name)
}

fn face_path_in(exe_dir: Option<&Path>, manifest_dir: &Path, name: &str) -> Option<PathBuf> {
    let executable_asset = exe_dir.map(|dir| dir.join("assets").join("face").join(name));
    let manifest_asset = manifest_dir.join("assets").join("face").join(name);
    executable_asset
        .into_iter()
        .chain(std::iter::once(manifest_asset))
        .find(|path| path.is_file())
}

/// 优先加载磁盘图像，缺少资源、读取失败或超过图片预算时用随程序发布的图像。
pub fn load(id: u16) -> Option<Arc<[u8]>> {
    load_with_override(id, face_path(id).as_deref())
}

fn load_with_override(id: u16, path: Option<&Path>) -> Option<Arc<[u8]>> {
    let index = face_index(id)?;
    if let Some(file) = path.and_then(|path| File::open(path).ok()) {
        let mut bytes = Vec::new();
        if file
            .take(MAX_IMAGE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .is_ok()
            && bytes.len() <= MAX_IMAGE_BYTES
        {
            return Some(bytes.into());
        }
    }
    Some(Arc::from(FACE_ASSETS[index].1))
}

fn face_index(id: u16) -> Option<usize> {
    FACE_ASSETS.binary_search_by_key(&id, |entry| entry.0).ok()
}

/// 判断表情 ID 是否存在。
pub fn has_face(id: u16) -> bool {
    face_index(id).is_some()
}

/// 获取所有可用的表情 ID
pub fn all_face_ids() -> impl Iterator<Item = u16> {
    FACE_ASSETS.iter().map(|entry| entry.0)
}

/// 根据表情 ID 获取表情名称
pub fn get_face_name(id: u16) -> Option<&'static str> {
    FACE_NAMES
        .binary_search_by_key(&id, |(fid, _)| *fid)
        .ok()
        .map(|idx| FACE_NAMES[idx].1)
}
