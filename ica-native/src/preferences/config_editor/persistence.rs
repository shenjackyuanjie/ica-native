//! 配置文本写盘：暂存校验、迁移备份和原子替换。

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 写同目录临时文件并校验 TOML，通过后原子替换原路径；任何失败都不修改原文件。
pub fn save_to(path: &Path, text: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temp = temp_path(path, parent);
    let result = stage_and_replace(path, &temp, text);
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 写同目录临时文件，校验临时文件内容，再原子替换目标。
fn stage_and_replace(path: &Path, temp: &Path, text: &str) -> Result<(), String> {
    stage_text(temp, text)?;
    replace_file(temp, path).map_err(|error| format!("替换配置文件失败：{error}"))
}

/// 只写临时文件并按完整 `IcaCfg` 校验 schema、私钥与端点；目标文件此时仍保持原样。
fn stage_text(temp: &Path, text: &str) -> Result<(), String> {
    fs::write(temp, text).map_err(|error| format!("写入临时文件失败：{error}"))?;
    let staged = fs::read_to_string(temp).map_err(|error| format!("读取临时文件失败：{error}"))?;
    let config: ica_config::IcaCfg =
        toml::from_str(&staged).map_err(|error| format!("配置格式错误：{error}"))?;
    crate::bridge::config::validate_cfg(&config).map_err(str::to_owned)
}

fn temp_path(path: &Path, parent: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(|| "config".into(), |name| name.to_string_lossy());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    parent.join(format!(".{name}.tmp-{}-{stamp}", std::process::id()))
}

/// 用已校验的新内容替换原路径，先排他写入并同步原版备份。
pub fn replace_with_backup(
    path: &Path,
    expected: &str,
    text: &str,
    backup: &Path,
) -> Result<(), &'static str> {
    fn unchanged(path: &Path, expected: &str) -> Result<(), &'static str> {
        let metadata = fs::symlink_metadata(path).map_err(|_| "无法读取原配置，请重新选择文件")?;
        if !metadata.is_file() || metadata.permissions().readonly() {
            return Err("只支持迁移可写的普通文件；请直接选择实际配置文件");
        }
        let current = fs::read_to_string(path).map_err(|_| "无法读取原配置，请重新选择文件")?;
        if current != expected {
            return Err("原配置已变化，请重新选择并检查后再迁移");
        }
        Ok(())
    }

    unchanged(path, expected)?;
    let temp = temp_path(path, path.parent().unwrap_or_else(|| Path::new(".")));
    create_synced(&temp, text).map_err(|_| "无法写入临时配置，原配置未修改")?;
    let result = (|| {
        unchanged(path, expected)?;
        create_synced(backup, expected).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                "同名 .bak 备份已存在，原配置未修改；请先移走已有备份"
            } else {
                "无法保存旧配置备份，原配置未修改"
            }
        })?;
        unchanged(path, expected)?;
        replace_file(&temp, path).map_err(|_| "无法替换配置，原配置未修改；已保留 .bak 备份")
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn create_synced(path: &Path, text: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

#[cfg(windows)]
fn replace_file(temp: &Path, path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let from: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // MoveFileExW 在同一目录内原地替换；失败时目标文件保持原样。
    let result = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(temp: &Path, path: &Path) -> io::Result<()> {
    fs::rename(temp, path)
}
