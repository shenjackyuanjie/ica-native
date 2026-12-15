//! 从旧 CPUI 数据根到新默认根的一次性导入。
//!
//! 只复制、不移动、不删除、不改写源文件；目标已存在一律保留目标。每个类别完成后
//! 写入 \`<data-root>/.migrations/<component>.done\`，之后不再执行该类别，因此用户
//! 在新根删除或修改的文件不会因重跑复活。显式数据根或旧模块变量覆盖的类别不导入。
//! 单个类别失败只记录日志并留待下次重试，不阻止启动。

#[cfg(test)]
mod tests;

use crate::paths::{
    Component, DataPaths, Environment, MIGRATIONS_DIR, Platform, SystemEnv, resolve,
};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

/// 与 CPUI 贴图库一致的镜像上限，避免迁移把异常大文件拖进数据根。
const MAX_STICKER_BYTES: u64 = 16 * 1024 * 1024;
const STICKER_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
const DB_SIDECARS: &[&str] = &["-wal", "-shm", "-journal"];

/// 一次迁移的结果摘要，供日志与测试核对。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// 实际复制到新根的文件数。
    pub copied: usize,
    /// 因目标已存在、符号链接或不符合条件而跳过的文件/条目数。
    pub skipped: usize,
    /// 本次失败、未写完成标记的类别名（下次启动会重试）。
    pub failed: Vec<&'static str>,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.failed.is_empty()
    }
}

#[derive(Default)]
struct Outcome {
    copied: usize,
    skipped: usize,
}

enum Step {
    NoSource,
    Processed(Outcome),
}

/// 以真实进程环境与当前平台执行一次迁移。
pub fn migrate_default(config_path: Option<&Path>) -> Report {
    migrate_with(&SystemEnv, Platform::current(), config_path)
}

/// 使用注入环境执行一次迁移，配置路径仅用于读取 \`sticker_path\` 候选。
pub fn migrate_with(
    env: &dyn Environment,
    platform: Platform,
    config_path: Option<&Path>,
) -> Report {
    let paths = resolve(env, platform);
    migrate(&paths, config_path)
}

/// 按已解析路径执行一次迁移。
pub fn migrate(paths: &DataPaths, config_path: Option<&Path>) -> Report {
    let mut report = Report::default();
    let Some(root) = paths.root() else {
        return report;
    };
    if paths.is_root_explicit() {
        return report;
    }
    let Some(legacy) = paths.legacy_cpui_root() else {
        return report;
    };

    if !paths.is_explicit(Component::Groups) {
        let source = legacy.join("groups");
        let target = root.join("groups");
        run_component(root, "groups", &mut report, || {
            copy_tree_missing(&source, &target)
        });
    }
    if !paths.is_explicit(Component::Shortcuts) {
        let source = legacy.join("shortcuts.json");
        let target = root.join("shortcuts.json");
        run_component(root, "shortcuts", &mut report, || {
            copy_single_source(&source, &target)
        });
    }
    if !paths.is_explicit(Component::Assistant) {
        let source = legacy.join("assistant.json");
        let target = root.join("assistant.json");
        run_component(root, "assistant", &mut report, || {
            copy_single_source(&source, &target)
        });
    }
    if !paths.is_explicit(Component::Lock) {
        let source = legacy.join("lock.json");
        let target = root.join("lock.json");
        run_component(root, "lock", &mut report, || {
            copy_single_source(&source, &target)
        });
    }
    if !paths.is_explicit(Component::RoomDownloads) {
        let source = legacy.join("room_downloads.json");
        let target = root.join("room_downloads.json");
        run_component(root, "room_downloads", &mut report, || {
            copy_single_source(&source, &target)
        });
    }
    if !paths.is_explicit(Component::Drafts) {
        let source = legacy.join("drafts");
        let target = root.join("drafts");
        run_component(root, "drafts", &mut report, || {
            copy_tree_missing(&source, &target)
        });
    }
    if !paths.is_explicit(Component::Databases) {
        let source = legacy.join("data").join("databases");
        let target = root.join("data").join("databases");
        run_component(root, "databases", &mut report, || {
            copy_databases(&source, &target)
        });
    }
    if !paths.is_explicit(Component::Stickers) {
        migrate_stickers(paths, config_path, &mut report);
    }
    report
}

fn run_component(
    root: &Path,
    component: &'static str,
    report: &mut Report,
    action: impl FnOnce() -> io::Result<Step>,
) {
    if marker_done(root, component) {
        return;
    }
    match action() {
        Ok(Step::NoSource) => {}
        Ok(Step::Processed(outcome)) => {
            report.copied += outcome.copied;
            report.skipped += outcome.skipped;
            if let Err(error) = mark_done(root, component) {
                tracing::warn!(component, %error, "写入数据迁移完成标记失败，下次启动将重试");
                report.failed.push(component);
            } else if outcome.copied > 0 {
                tracing::info!(
                    component,
                    copied = outcome.copied,
                    skipped = outcome.skipped,
                    "已将旧数据复制到 ica-native 数据根"
                );
            }
        }
        Err(error) => {
            tracing::warn!(component, %error, "旧数据迁移失败，将在下次启动重试");
            report.failed.push(component);
        }
    }
}

fn marker_path(root: &Path, component: &str) -> PathBuf {
    root.join(MIGRATIONS_DIR).join(format!("{component}.done"))
}

fn marker_done(root: &Path, component: &str) -> bool {
    fs::symlink_metadata(marker_path(root, component))
        .is_ok_and(|meta| meta.file_type().is_file() && !meta.file_type().is_symlink())
}

fn mark_done(root: &Path, component: &str) -> io::Result<()> {
    let path = marker_path(root, component);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, b"v1\n")
}

/// 目标已存在（文件、目录或符号链接）一律跳过；只在新文件上排他创建并落稳。
fn copy_missing_file(source: &Path, target: &Path, outcome: &mut Outcome) -> io::Result<()> {
    match fs::symlink_metadata(target) {
        Ok(_) => {
            outcome.skipped += 1;
            return Ok(());
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut file = match OpenOptions::new().write(true).create_new(true).open(target) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            outcome.skipped += 1;
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let copied = (|| -> io::Result<()> {
        let mut source_file = File::open(source)?;
        io::copy(&mut source_file, &mut file)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = copied {
        drop(file);
        let _ = fs::remove_file(target);
        return Err(error);
    }
    outcome.copied += 1;
    Ok(())
}

fn copy_single_source(source: &Path, target: &Path) -> io::Result<Step> {
    let meta = match fs::symlink_metadata(source) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Step::NoSource),
        Err(error) => return Err(error),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Ok(Step::NoSource);
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut outcome = Outcome::default();
    copy_missing_file(source, target, &mut outcome)?;
    Ok(Step::Processed(outcome))
}

/// 目标根目录必须是真实目录：已存在但不是普通目录（含符号链接）时报错并留待处理。
fn prepare_target_dir(target: &Path) -> io::Result<()> {
    match fs::symlink_metadata(target) {
        Ok(meta) if meta.file_type().is_dir() && !meta.file_type().is_symlink() => Ok(()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "目标路径已存在且不是普通目录",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir_all(target),
        Err(error) => Err(error),
    }
}

fn ensure_real_dir(path: &Path, outcome: &mut Outcome) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() && !meta.file_type().is_symlink() => Ok(true),
        Ok(_) => {
            outcome.skipped += 1;
            Ok(false)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(path)?;
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

fn copy_dir_entries(source: &Path, target: &Path, outcome: &mut Outcome) -> io::Result<()> {
    let mut entries = fs::read_dir(source)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = entry.file_type()?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        if file_type.is_symlink() {
            outcome.skipped += 1;
        } else if file_type.is_dir() {
            if ensure_real_dir(&to, outcome)? {
                copy_dir_entries(&from, &to, outcome)?;
            }
        } else if file_type.is_file() {
            copy_missing_file(&from, &to, outcome)?;
        } else {
            outcome.skipped += 1;
        }
    }
    Ok(())
}

fn copy_tree_missing(source: &Path, target: &Path) -> io::Result<Step> {
    let meta = match fs::symlink_metadata(source) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Step::NoSource),
        Err(error) => return Err(error),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Ok(Step::NoSource);
    }
    prepare_target_dir(target)?;
    let mut outcome = Outcome::default();
    copy_dir_entries(source, target, &mut outcome)?;
    Ok(Step::Processed(outcome))
}

/// 只复制历史库主文件及其附属日志；目标已有同名主库时整个库（含 sidecar）让位给目标。
fn copy_databases(source: &Path, target: &Path) -> io::Result<Step> {
    let meta = match fs::symlink_metadata(source) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Step::NoSource),
        Err(error) => return Err(error),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Ok(Step::NoSource);
    }
    prepare_target_dir(target)?;
    let mut names: Vec<String> = fs::read_dir(source)?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    let mut outcome = Outcome::default();
    let mut copied_bases = HashSet::new();
    for name in &names {
        if !name.ends_with(".db") {
            continue;
        }
        let from = source.join(name);
        let file_meta = match fs::symlink_metadata(&from) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if file_meta.file_type().is_symlink() || !file_meta.file_type().is_file() {
            outcome.skipped += 1;
            continue;
        }
        let to = target.join(name);
        let before = outcome.copied;
        copy_missing_file(&from, &to, &mut outcome)?;
        if outcome.copied > before {
            copied_bases.insert(name.as_str());
        }
    }
    for name in &names {
        let Some((base, _)) = DB_SIDECARS
            .iter()
            .find_map(|suffix| name.strip_suffix(suffix).map(|base| (base, suffix)))
        else {
            continue;
        };
        if !base.ends_with(".db") || !copied_bases.contains(base) {
            outcome.skipped += 1;
            continue;
        }
        let from = source.join(name);
        let file_meta = match fs::symlink_metadata(&from) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if file_meta.file_type().is_symlink() || !file_meta.file_type().is_file() {
            outcome.skipped += 1;
            continue;
        }
        copy_missing_file(&from, &target.join(name), &mut outcome)?;
    }
    Ok(Step::Processed(outcome))
}

fn configured_sticker_path(config_path: Option<&Path>) -> Option<PathBuf> {
    let config_path = config_path?;
    let text = fs::read_to_string(config_path).ok()?;
    // 贴图迁移只读取旧配置遗留的 `sticker_path`；它已不属于 IcaCfg，不参与常规加载。
    let table: toml::Table = toml::from_str(&text).ok()?;
    let raw = table.get("sticker_path")?.as_str()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

fn migrate_stickers(paths: &DataPaths, config_path: Option<&Path>, report: &mut Report) {
    let Some(root) = paths.root() else {
        return;
    };
    if marker_done(root, "stickers") {
        return;
    }
    let Some(target) = paths.stickers_dir() else {
        return;
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push = |candidate: PathBuf| {
        let Ok(meta) = fs::symlink_metadata(&candidate) else {
            return;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return;
        }
        let key = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
        if seen.insert(key) {
            candidates.push(candidate);
        }
    };
    if let Some(legacy) = paths.legacy_cpui_root() {
        push(legacy.join("stickers"));
    }
    if let Some(configured) = configured_sticker_path(config_path) {
        push(configured);
    }
    push(paths.icalingua_stickers_dir().to_path_buf());
    push(paths.legacy_client_data_root().join("stickers"));
    if candidates.is_empty() {
        return;
    }
    if let Err(error) = prepare_target_dir(target) {
        tracing::warn!(component = "stickers", %error, "贴图迁移目标目录不可用，将在下次启动重试");
        report.failed.push("stickers");
        return;
    }
    let mut outcome = Outcome::default();
    let mut failed = false;
    for candidate in &candidates {
        if let Err(error) = copy_sticker_source(candidate, target, &mut outcome) {
            tracing::warn!(component = "stickers", %error, "读取旧贴图来源失败，将在下次启动重试");
            failed = true;
        }
    }
    report.copied += outcome.copied;
    report.skipped += outcome.skipped;
    if failed {
        report.failed.push("stickers");
        return;
    }
    if let Err(error) = mark_done(root, "stickers") {
        tracing::warn!(component = "stickers", %error, "写入贴图迁移完成标记失败，下次启动将重试");
        report.failed.push("stickers");
        return;
    }
    if outcome.copied > 0 {
        tracing::info!(
            component = "stickers",
            copied = outcome.copied,
            skipped = outcome.skipped,
            "已将旧贴图复制到 ica-native 贴图目录"
        );
    }
}

fn valid_segment(seg: &str) -> bool {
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

fn supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            STICKER_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

fn sticker_file_allowed(path: &Path) -> io::Result<bool> {
    if !supported_image(path) {
        return Ok(false);
    }
    let meta = fs::symlink_metadata(path)?;
    Ok(meta.file_type().is_file()
        && !meta.file_type().is_symlink()
        && meta.len() <= MAX_STICKER_BYTES)
}

fn copy_sticker_source(source: &Path, target: &Path, outcome: &mut Outcome) -> io::Result<()> {
    let mut entries = fs::read_dir(source)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = entry.file_type()?;
        let from = entry.path();
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            outcome.skipped += 1;
            continue;
        };
        if file_type.is_symlink() || !valid_segment(name) {
            outcome.skipped += 1;
            continue;
        }
        if file_type.is_file() {
            if sticker_file_allowed(&from)? {
                copy_missing_file(&from, &target.join(name), outcome)?;
            } else {
                outcome.skipped += 1;
            }
        } else if file_type.is_dir() {
            let category_target = target.join(name);
            let mut children = fs::read_dir(&from)?.collect::<Result<Vec<_>, _>>()?;
            children.sort_by_key(|entry| entry.file_name());
            for child in children {
                let child_type = child.file_type()?;
                let child_from = child.path();
                let child_name_os = child.file_name();
                let Some(child_name) = child_name_os.to_str() else {
                    outcome.skipped += 1;
                    continue;
                };
                if child_type.is_symlink()
                    || !child_type.is_file()
                    || !valid_segment(child_name)
                    || !sticker_file_allowed(&child_from)?
                {
                    outcome.skipped += 1;
                    continue;
                }
                if !ensure_real_dir(&category_target, outcome)? {
                    break;
                }
                copy_missing_file(&child_from, &category_target.join(child_name), outcome)?;
            }
        } else {
            outcome.skipped += 1;
        }
    }
    Ok(())
}
