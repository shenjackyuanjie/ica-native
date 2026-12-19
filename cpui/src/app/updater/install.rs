//! 便携程序的同目录替换。仅在用户点了重启更新后调用。

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests;

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use super::github::Downloaded;
use super::platform;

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
        || !platform::installable(target)
        || !std::fs::symlink_metadata(staged).is_ok_and(|meta| meta.is_file())
    {
        return Err("程序路径已变化，请重新下载或手动更新");
    }
    downloaded.recheck()?;
    let original_name = if cfg!(windows) {
        target.file_stem()
    } else {
        target.file_name()
    };
    let mut backup_name = original_name.ok_or("程序文件名无效")?.to_os_string();
    backup_name.push(concat!(".previous-", env!("CARGO_PKG_VERSION")));
    if cfg!(windows) {
        backup_name.push(".exe");
    }
    let backup = target.with_file_name(backup_name);
    replace(staged, target, &backup)?;
    *restart = Some(Restart {
        target: downloaded.target,
        backup,
        args,
    });
    Ok(())
}

#[cfg(not(target_os = "linux"))]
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

#[cfg(target_os = "linux")]
fn replace(staged: &Path, target: &Path, backup: &Path) -> Result<(), &'static str> {
    use std::fs::{self, File, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let mode = fs::metadata(target)
        .map_err(|_| "无法读取旧程序权限")?
        .permissions()
        .mode();
    if mode & 0o100 == 0 {
        return Err("当前程序没有用户执行权限，请手动更新");
    }
    // 保留普通执行权限，不继承 setuid/setgid；先写权限和同步，再碰旧程序。
    let file = File::open(staged).map_err(|_| "无法读取暂存更新，原程序未修改")?;
    file.set_permissions(Permissions::from_mode(mode & 0o777))
        .and_then(|()| file.sync_all())
        .map_err(|_| "无法设置更新附件的执行权限，原程序未修改")?;
    drop(file);
    fs::hard_link(target, backup).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => "同版本的旧程序备份已存在，未修改程序；请先移走已有备份",
        _ => "无法在同目录备份程序，请手动更新",
    })?;
    if fs::rename(staged, target).is_err() {
        return Err(if fs::remove_file(backup).is_ok() {
            "无法替换程序，原程序未修改"
        } else {
            "无法替换程序，原程序未修改；同目录保留了备份"
        });
    }
    // 旧程序已由硬链接保留，替换点没有空窗。目录不支持同步时不删除备份。
    if let Some(parent) = target.parent()
        && File::open(parent).and_then(|dir| dir.sync_all()).is_err()
    {
        tracing::warn!("更新已替换，未能同步程序目录；旧程序备份已保留");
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

#[cfg(target_os = "linux")]
fn move_file(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    debug_assert!(replace, "Linux 路径只用原子改名回退");
    std::fs::rename(from, to)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn move_file(_from: &Path, _to: &Path, _replace: bool) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
