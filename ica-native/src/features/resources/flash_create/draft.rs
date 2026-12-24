//! 闪传文件集草稿：把本地路径转换为安全、可校验的远端相对路径树。
//!
//! 本模块只负责文件系统读取与清单编辑，不发起网络请求。路径校验、符号链接拒绝、
//! 深度/数量上限集中在这里，上传流程因此可以把 `Entry` 当作已经验证过的输入使用。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 10_000;
const MAX_DEPTH: usize = 64;

#[derive(Clone)]
pub struct Entry {
    /// 文件集内使用 `/` 分隔的相对路径，永远不包含盘符或父目录跳转。
    pub relative: String,
    /// 本地文件来源；目录项为 `None`。
    pub source: Option<PathBuf>,
    /// 文件字节数，目录项为零，上传前会再次核对文件是否发生变化。
    pub size: u64,
}

impl Entry {
    /// 返回此项是否是目录。
    pub fn directory(&self) -> bool {
        self.source.is_none()
    }
}

/// 导入文件或目录，并为重复的顶层名称生成稳定的 `(2)`、`(3)` 后缀。
pub fn import(paths: Vec<PathBuf>, existing: &[Entry]) -> Result<Vec<Entry>, &'static str> {
    let mut output = Vec::new();
    let mut roots: HashSet<_> = existing
        .iter()
        .filter(|e| !e.relative.contains('/'))
        .map(|e| key(&e.relative))
        .collect();
    let mut seen = HashSet::new();
    for path in paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("无法使用所选路径的名称")?;
        let mut relative = name.to_owned();
        let (stem, suffix) = name
            .rsplit_once('.')
            .filter(|(stem, _)| !stem.is_empty())
            .map_or((name, ""), |(stem, suffix)| {
                (stem, &name[name.len() - suffix.len() - 1..])
            });
        for index in 2.. {
            if roots.insert(key(&relative)) {
                break;
            }
            relative = format!("{stem} ({index}){suffix}");
        }
        collect(path, relative, existing.len(), &mut output)?;
    }
    Ok(output)
}

fn collect(
    path: PathBuf,
    relative: String,
    existing: usize,
    out: &mut Vec<Entry>,
) -> Result<(), &'static str> {
    validate_path(&relative)?;
    if existing + out.len() >= MAX_ENTRIES {
        return Err("一次最多添加 10000 个文件及目录项目");
    }
    let metadata = std::fs::symlink_metadata(&path).map_err(|_| "无法读取所选项目")?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err("不支持符号链接或重解析点");
        }
    }
    if metadata.is_file() {
        out.push(Entry {
            relative,
            source: Some(path),
            size: metadata.len(),
        });
    } else if metadata.is_dir() {
        out.push(Entry {
            relative: relative.clone(),
            source: None,
            size: 0,
        });
        let mut children = Vec::new();
        for child in std::fs::read_dir(path).map_err(|_| "无法读取所选目录")? {
            if existing + out.len() + children.len() >= MAX_ENTRIES {
                return Err("一次最多添加 10000 个文件及目录项目");
            }
            children.push(child.map_err(|_| "无法读取目录项目")?.path());
        }
        children.sort();
        for child in children {
            let name = child
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("所选目录含有无效的文件名")?;
            let destination = format!("{relative}/{name}");
            collect(child, destination, existing, out)?;
        }
    } else {
        return Err("不支持符号链接或特殊文件");
    }
    Ok(())
}

fn key(path: &str) -> String {
    path.to_lowercase()
}

fn validate_path(path: &str) -> Result<(), &'static str> {
    if path.len() > 4096
        || path.split('/').count() > MAX_DEPTH
        || path.split('/').any(|part| {
            part.trim().is_empty()
                || matches!(part, "." | "..")
                || part
                    .chars()
                    .any(|c| c.is_control() || "<>:\u{22}\\|?*".contains(c))
        })
    {
        return Err("文件集内路径无效，请使用斜杠分隔目录和名称");
    }
    Ok(())
}

fn within(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|tail| tail.starts_with('/'))
}

fn validate_tree(entries: &[Entry]) -> Result<(), &'static str> {
    if entries.len() > MAX_ENTRIES {
        return Err("一次最多添加 10000 个文件及目录项目");
    }
    let mut names = HashSet::new();
    for entry in entries {
        validate_path(&entry.relative)?;
        if !names.insert(key(&entry.relative)) {
            return Err("文件集内已有同名项目");
        }
    }
    let directories: HashSet<_> = entries
        .iter()
        .filter(|entry| entry.directory())
        .map(|e| e.relative.as_str())
        .collect();
    for entry in entries {
        if let Some((parent, _)) = entry.relative.rsplit_once('/')
            && !directories.contains(parent)
        {
            return Err("请先创建或导入目标目录");
        }
    }
    Ok(())
}

/// 将新增条目合并进草稿；校验失败时恢复原列表，避免半棵目录树留在界面中。
pub fn extend(entries: &mut Vec<Entry>, more: Vec<Entry>) -> Result<(), &'static str> {
    let end = entries.len();
    entries.extend(more);
    if let Err(err) = validate_tree(entries) {
        entries.truncate(end);
        return Err(err);
    }
    entries.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(())
}

/// 删除指定路径及其所有后代条目。
pub fn remove(entries: &mut Vec<Entry>, path: &str) {
    entries.retain(|e| !within(&e.relative, path));
}

/// 将目录或文件移动到新的相对路径，并拒绝把目录移动到自身内部。
pub fn relocate(entries: &mut Vec<Entry>, from: &str, to: &str) -> Result<(), &'static str> {
    if from == to {
        return Ok(());
    }
    if within(to, from) {
        return Err("不能把目录移入自身");
    }
    let mut changed = entries.clone();
    for entry in &mut changed {
        if within(&entry.relative, from) {
            entry.relative = format!("{to}{}", &entry.relative[from.len()..]);
        }
    }
    validate_tree(&changed)?;
    changed.sort_by(|a, b| a.relative.cmp(&b.relative));
    *entries = changed;
    Ok(())
}

/// 按扩展名映射 QQ 闪传文件类型编号；未知类型使用通用文件编号。
pub fn file_type(name: &str) -> u32 {
    let ext = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "avif" => 26,
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "flv" => 2,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" => 1,
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" => 4,
        "doc" | "docx" | "rtf" | "odt" => 3,
        "xls" | "xlsx" | "csv" => 6,
        "ppt" | "pptx" => 7,
        "html" | "htm" => 8,
        "txt" | "md" | "log" => 10,
        "pdf" => 9,
        "apk" => 5,
        "psd" => 12,
        "ai" => 15,
        "ipa" => 17,
        "dmg" => 23,
        "pkg" => 24,
        _ => 11,
    }
}
