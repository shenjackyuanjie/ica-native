//! 只保存 CPUI 独立的本机状态：账号分组覆盖与快捷会话，不读取原版配置，也不发送 Bridge 命令。

#[cfg(test)]
#[path = "tests/storage.rs"]
mod tests;

use crate::groups::{ChatGroups, Groups};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

/// 快捷会话文件名；与分组文件分开，损坏时互不影响。
pub const SHORTCUTS_FILE: &str = "shortcuts.json";

#[derive(Default)]
pub enum Store {
    #[default]
    Memory,
    File(PathBuf),
    // 加载出错时仍能浏览服务器分组，禁止用它覆盖可能可恢复的旧文件。
    Blocked,
}

fn directory() -> Option<PathBuf> {
    let path = |name: &str| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = path("ICA_CPUI_GROUPS_DIR") {
        return Some(dir);
    }
    #[cfg(windows)]
    let base = path("LOCALAPPDATA")?;
    #[cfg(not(windows))]
    let base = path("XDG_DATA_HOME").or_else(|| path("HOME").map(|p| p.join(".local/share")))?;
    Some(base.join("ica-cpui").join("groups"))
}

/// 会话级本机状态放在 `ica-cpui` 根目录，与分组同级。
/// 测试构建不接触真实用户目录，落盘规则由 `read_shortcuts` / `write_shortcuts` 的临时目录覆盖。
fn state_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    directory().and_then(|dir| dir.parent().map(Path::to_path_buf))
}

// 同目录先写临时文件，再原子替换；写入中断不会截断上次的内容。
fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp).map_err(|_| "无法创建本机状态临时文件")?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    if written.and_then(|()| fs::rename(&temp, path)).is_err() {
        let _ = fs::remove_file(temp);
        return Err("保存本机状态失败，已保留原内容".into());
    }
    Ok(())
}

fn read_shortcuts(dir: Option<&Path>) -> Vec<(String, i64)> {
    let Some(dir) = dir else {
        return Vec::new();
    };
    let Ok(bytes) = fs::read(dir.join(SHORTCUTS_FILE)) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn write_shortcuts(dir: Option<&Path>, shortcuts: &[(String, i64)]) -> Result<(), String> {
    let Some(dir) = dir else {
        return Ok(());
    };
    let data = serde_json::to_vec(shortcuts).map_err(|_| "无法编码快捷会话")?;
    fs::create_dir_all(dir).map_err(|_| "无法创建本机状态目录")?;
    atomic_write(&dir.join(SHORTCUTS_FILE), &data)
}

impl Groups {
    /// 仅在演示入口或 Bridge 已确认账号身份时绑定。未绑定的实例只使用内存。
    pub fn load_local(&mut self, account: usize, key: &str) -> Result<(), String> {
        self.load_from(account, key, directory())
    }

    fn load_from(&mut self, account: usize, key: &str, dir: Option<PathBuf>) -> Result<(), String> {
        let state = self.changed(account);
        state.store = Store::Blocked;
        state.refresh(|s| s.local = None);
        let dir = dir.ok_or("无法定位分组目录，请指定 ICA_CPUI_GROUPS_DIR")?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("分组存储标识无效".into());
        }
        let path = dir.join(format!("{key}.json"));
        match fs::read(&path) {
            Ok(bytes) => {
                let local =
                    serde_json::from_slice(&bytes).map_err(|_| "本地分组格式错误，未覆盖原文件")?;
                state.refresh(|s| s.local = Some(local));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err("无法读取本地分组，请检查目录权限".into()),
        }
        state.store = Store::File(path);
        Ok(())
    }

    /// 分组文件键：与本地分组覆盖同名的账号键（Bridge 地址 + 登录身份）。
    /// 账号序号会随配置增删而指向别人，落盘状态一律用它定位账号。
    pub fn local_key(&self, account: usize) -> Option<String> {
        match &self.accounts.get(&account)?.store {
            Store::File(path) => path.file_stem()?.to_str().map(str::to_owned),
            Store::Memory | Store::Blocked => None,
        }
    }

    /// 快捷会话按（账号键, 协议房间号）保存：重启后列表下标和账号序号都会变。
    /// 旧版本按账号序号存过，读不进来就整份当损坏丢弃，不猜。
    pub fn shortcuts(&self) -> Vec<(String, i64)> {
        read_shortcuts(state_dir().as_deref())
    }

    pub fn save_shortcuts(&self, shortcuts: &[(String, i64)]) -> Result<(), String> {
        write_shortcuts(state_dir().as_deref(), shortcuts)
    }
}

impl Store {
    pub fn save(&self, groups: &ChatGroups) -> Result<(), String> {
        let path = match self {
            Self::Memory => return Ok(()),
            Self::Blocked => return Err("本地分组未能载入，请修复后重新启动".into()),
            Self::File(path) => path,
        };
        let data = serde_json::to_vec(groups).map_err(|_| "无法编码分组")?;
        fs::create_dir_all(path.parent().unwrap()).map_err(|_| "无法创建本地分组目录")?;
        atomic_write(path, &data).map_err(|error| {
            if error.starts_with("保存") {
                error
            } else {
                "保存分组失败，已保留原分组".to_owned()
            }
        })
    }

    pub fn clear(&self) -> Result<(), String> {
        if let Self::File(path) = self
            && let Err(e) = fs::remove_file(path)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err("无法移除本地分组，已保留原分组".into());
        }
        Ok(())
    }
}
