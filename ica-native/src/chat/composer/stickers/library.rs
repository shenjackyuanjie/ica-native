//! 本地贴图库：分类目录的增删改，以及选择器的可见顺序。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::chat::composer::stickers::{
    LocalSticker, StickerHub, is_supported_image, valid_segment,
};
use crate::model::MAX_IMAGE_BYTES;
use crate::preferences::StickerSort;

use super::market::PackKey;

/// 商品整包隐藏暂存；在最后一张图片校验通过之前，现有图库和同步扫描都看不到。
pub struct StagedPack {
    staging: tempfile::TempDir,
    dest: PathBuf,
    category: String,
    expected: usize,
    written: usize,
}

impl StagedPack {
    pub fn new(root: &Path, key: PackKey, expected: usize) -> Result<Self, &'static str> {
        let kind = if key.small { "小" } else { "大" };
        let category = format!("商城-{kind}-{}", key.id);
        fs::create_dir_all(root).map_err(|_| "无法创建贴图库")?;
        let dest = root.join(&category);
        if dest.exists() {
            return Err("此表情包已存在，不覆盖现有贴图");
        }
        let staging = tempfile::Builder::new()
            .prefix(".market-")
            .tempdir_in(root)
            .map_err(|_| "无法创建表情包暂存目录")?;
        Ok(Self {
            staging,
            dest,
            category,
            expected,
            written: 0,
        })
    }

    pub fn add(&mut self, name: &str, bytes: &[u8]) -> Result<(), &'static str> {
        let dest = self.staging.path().join(name);
        if !valid_segment(name)
            || !is_supported_image(&dest)
            || bytes.is_empty()
            || bytes.len() > MAX_IMAGE_BYTES
            || crate::media::viewer::decode(bytes).is_none()
        {
            return Err("表情包包含无效的图片");
        }
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dest)
            .and_then(|mut file| file.write_all(bytes))
            .map_err(|_| "暂存表情图片失败")?;
        self.written += 1;
        Ok(())
    }

    pub fn publish(self) -> Result<(String, usize), &'static str> {
        if self.written == 0 || self.written != self.expected {
            return Err("表情包尚未下载完整");
        }
        if self.dest.exists() {
            return Err("此表情包已存在，不覆盖现有贴图");
        }
        fs::rename(self.staging.path(), &self.dest).map_err(|_| "无法发布完整的表情包")?;
        Ok((self.category, self.written))
    }
}

impl StickerHub {
    /// 选择器的可见列表：默认沿用按路径排好的旧顺序。
    ///
    /// 最新/最早添加按文件修改时间排序，同一时间保持路径顺序（稳定排序），读不到修改时间的
    /// 条目始终排在末尾；只影响显示层，不改动 locals 本身与同步、移动所用的顺序。
    pub fn picker_items(&self, sort: StickerSort) -> Vec<LocalSticker> {
        let mut items: Vec<LocalSticker> = self
            .locals
            .iter()
            .filter(|sticker| sticker.category == self.selected_category)
            .cloned()
            .collect();
        match sort {
            StickerSort::Default => {}
            StickerSort::Newest => items.sort_by(|a, b| {
                b.modified
                    .cmp(&a.modified)
                    .then_with(|| a.rel_path.cmp(&b.rel_path))
            }),
            StickerSort::Oldest => items.sort_by(|a, b| {
                // 读不到修改时间的条目无论哪种时间排序都落到末尾。
                let time = match (a.modified, b.modified) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                };
                time.then_with(|| a.rel_path.cmp(&b.rel_path))
            }),
        }
        items
    }

    pub fn create_category(&mut self, name: &str) -> Result<(), &'static str> {
        let trimmed = name.trim();
        if !valid_segment(trimmed) {
            return Err("分类名不能包含路径分隔符或特殊字符");
        }
        let Some(root) = self.library_root() else {
            return Err("无法定位贴图目录");
        };
        fs::create_dir_all(root.join(trimmed)).map_err(|_| "创建贴图分类失败")?;
        self.selected_category = trimmed.to_owned();
        self.library_changed();
        Ok(())
    }

    pub fn import_files(&mut self, paths: &[PathBuf]) -> Result<usize, &'static str> {
        self.ensure_loaded();
        let Some(root) = self.library_root() else {
            return Err("无法定位贴图目录");
        };
        let target_dir = if self.selected_category.is_empty() {
            root
        } else {
            root.join(&self.selected_category)
        };
        fs::create_dir_all(&target_dir).map_err(|_| "无法创建贴图目录")?;
        let mut count = 0usize;
        for src in paths {
            if !src.is_file() || !is_supported_image(src) {
                continue;
            }
            let Some(name) = src.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !valid_segment(name) {
                continue;
            }
            let Ok(bytes) = fs::read(src) else {
                continue;
            };
            if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
                continue;
            }
            if crate::media::viewer::decode(&bytes).is_none() {
                continue;
            }
            let dest = target_dir.join(name);
            if fs::write(&dest, bytes).is_ok() {
                count += 1;
            }
        }
        if count > 0 {
            self.library_changed();
        }
        Ok(count)
    }

    pub fn delete_local(&mut self, rel_path: &str) -> Result<(), &'static str> {
        if let Some(pos) = self.locals.iter().position(|s| s.rel_path == rel_path) {
            let full = self.locals[pos].full_path.clone();
            fs::remove_file(full).map_err(|_| "删除贴图失败")?;
            self.library_changed();
        }
        Ok(())
    }

    pub fn move_local(&mut self, rel_path: &str, category: &str) -> Result<(), &'static str> {
        let Some(root) = self.library_root() else {
            return Err("无法定位贴图目录");
        };
        if !category.is_empty() && !valid_segment(category) {
            return Err("目标分类无效");
        }
        let Some(item) = self.locals.iter().find(|s| s.rel_path == rel_path).cloned() else {
            return Err("找不到贴图");
        };
        let dest_dir = if category.is_empty() {
            root
        } else {
            root.join(category)
        };
        fs::create_dir_all(&dest_dir).map_err(|_| "创建目标目录失败")?;
        fs::rename(&item.full_path, dest_dir.join(&item.name)).map_err(|_| "移动贴图失败")?;
        self.library_changed();
        Ok(())
    }
}
