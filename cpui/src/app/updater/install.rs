//! Windows 便携程序的同目录替换。仅在用户点了重启更新后调用。

#[cfg(all(test, windows))]
mod tests;

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use super::github::Downloaded;

struct Restart {
    target: PathBuf,
    backup: PathBuf,
    args: Vec<OsString>,
}

static RESTART: Mutex<Option<Restart>> = Mutex::new(None);

pub fn prepare(downloaded: Downloaded, args: Vec<OsString>) -> Result<(), &'static str> {
    let mut restart = RESTART.lock().map_err(|_| "更新状态无法读取")?;
    if restart.is_some() {
        return Err("已有更新正在等待重启");
    }
    let target = downloaded.target.as_path();
    let staged: &Path = downloaded.staged.as_ref();
    if target.parent().is_none()
        || target.parent() != staged.parent()
        || std::env::current_exe().ok().as_deref() != Some(target)
        || !std::fs::symlink_metadata(target).is_ok_and(|meta| meta.is_file())
        || !std::fs::symlink_metadata(staged).is_ok_and(|meta| meta.is_file())
    {
        return Err("程序路径已变化，请重新下载或手动更新");
    }
    downloaded.recheck()?;
    let mut backup_name = target.file_stem().ok_or("程序文件名无效")?.to_os_string();
    backup_name.push(concat!(".previous-", env!("CARGO_PKG_VERSION"), ".exe"));
    let backup = target.with_file_name(backup_name);
    replace(staged, target, &backup)?;
    *restart = Some(Restart {
        target: downloaded.target,
        backup,
        args,
    });
    Ok(())
}

fn replace(staged: &Path, target: &Path, backup: &Path) -> Result<(), &'static str> {
    move_file(target, backup, false).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            "同版本的旧程序备份已存在，未修改程序；请先移走已有备份"
        } else {
            "无法备份当前程序，未修改程序；请尝试手动更新"
        }
    })?;
    if move_file(staged, target, false).is_err() {
        return Err(if move_file(backup, target, false).is_ok() {
            "安装更新失败，已恢复原程序"
        } else {
            "安装更新未完成；原程序仍在同目录的 previous 备份中"
        });
    }
    Ok(())
}

/// 正常关闭窗口和 Bridge 后按更新前的实际会话模式启动。创建进程失败就尝试恢复旧程序。
pub fn restart() -> anyhow::Result<()> {
    let Some(restart) = RESTART
        .lock()
        .map_err(|_| anyhow::anyhow!("更新状态无法读取"))?
        .take()
    else {
        return Ok(());
    };
    let launch = || Command::new(&restart.target).args(&restart.args).spawn();
    if launch().is_ok() {
        return Ok(());
    }
    if move_file(&restart.backup, &restart.target, true).is_ok() {
        tracing::warn!("新版未能启动，已恢复原程序");
        let _ = launch();
        anyhow::bail!("新版未能启动，已恢复原程序");
    }
    anyhow::bail!("新版未能启动；旧程序仍在同目录的 previous 备份中");
}

#[cfg(windows)]
fn move_file(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    let flags = MOVEFILE_WRITE_THROUGH
        | if replace {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
    // 两个路径都由本机安装位置生成，并在调用期间持有 NUL 终止的缓冲区。
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn move_file(_from: &Path, _to: &Path, _replace: bool) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
