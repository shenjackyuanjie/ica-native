//! 只保存 CPUI 独立的账号分组覆盖，不读取原版配置，也不发送 Bridge 命令。

#[cfg(test)]
#[path = "tests/storage.rs"]
mod tests;

use crate::groups::{ChatGroups, Groups};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
};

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
        // 同目录先完成临时文件，再原子替换，写入中断不截断上次的分组。
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&temp).map_err(|_| "无法创建分组临时文件")?;
        let written = file.write_all(&data).and_then(|()| file.sync_all());
        drop(file);
        if written.and_then(|()| fs::rename(&temp, path)).is_err() {
            let _ = fs::remove_file(temp);
            return Err("保存分组失败，已保留原分组".into());
        }
        Ok(())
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
