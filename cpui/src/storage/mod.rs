//! 本地历史库（A07 只读离线历史 / G14 Bridge 同步本地数据库）。
//!
//! - 同步：真实连接时把已确认账号的房间、分组快照与消息事件写进 `<数据目录>/databases/<uin>.db`，
//!   一个账号一个文件，账号之间不共享连接也不共享行。
//! - 只读：`--offline <账号或.db路径>` 或 `--read-only <账号或.db路径>` 以 `SQLITE_OPEN_READ_ONLY` 打开，
//!   不建文件、不写库、不发命令；只读会话禁止发送与模拟来信。

mod db;
mod history;
mod sync;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use crate::model::Chat;

pub use history::{History, fetch_local};

/// 挂在 `Chat` 上的本地库状态；默认全空，测试与离线演示不读写用户目录。
#[derive(Default)]
pub struct Storage {
    /// 只读离线历史（A07）。
    pub local: Option<History>,
    /// Bridge 实时事件镜像（G14）。
    pub mirror: Option<sync::Mirror>,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// 本地数据目录：`ICA_CPUI_DATA_DIR` 优先，否则 `%LOCALAPPDATA%/ica-cpui/data`（类 Unix 用 `$XDG_DATA_HOME`）。
pub fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = env_path("ICA_CPUI_DATA_DIR") {
        return Some(dir);
    }
    #[cfg(windows)]
    let base = env_path("LOCALAPPDATA")?;
    #[cfg(not(windows))]
    let base =
        env_path("XDG_DATA_HOME").or_else(|| env_path("HOME").map(|p| p.join(".local/share")))?;
    Some(base.join("ica-cpui").join("data"))
}

/// 账号 UIN 对应的库文件；目录布局与 Electron 的 `<userData>/data/databases/<uin>.db` 一致。
pub fn database_path(dir: &Path, uin: i64) -> PathBuf {
    dir.join("databases").join(format!("{uin}.db"))
}

/// 解析 `--offline` 的目标：纯数字按账号 UIN 找数据目录，其余按数据库文件路径。
pub fn resolve_target(target: &str) -> Result<(PathBuf, i64), String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("需要账号 UIN 或历史库文件路径".into());
    }
    let path = Path::new(trimmed);
    let looks_like_path = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
        || trimmed.contains('/')
        || trimmed.contains('\\');
    if looks_like_path {
        if !path.is_file() {
            return Err(format!("本地历史库不存在：{}", path.display()));
        }
        let uin = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.parse::<i64>().ok())
            .unwrap_or(0);
        return Ok((path.to_path_buf(), uin));
    }
    let uin: i64 = trimmed
        .parse()
        .map_err(|_| format!("无法识别的离线目标：{trimmed}（应为账号 UIN 或 .db 路径）"))?;
    if uin <= 0 {
        return Err(format!("账号 UIN 无效：{trimmed}"));
    }
    let dir = data_dir().ok_or("无法定位本地历史数据目录（可设置 ICA_CPUI_DATA_DIR）")?;
    let path = database_path(&dir, uin);
    if !path.is_file() {
        return Err(format!("账号 {uin} 的本地历史库不存在：{}", path.display()));
    }
    Ok((path, uin))
}

/// 离线只读打开：返回装满房间与首屏历史的 `Chat`；任何失败都给出可读原因，不创建空库顶替。
pub fn open_offline(target: &str) -> Result<Chat, String> {
    let (path, uin) = resolve_target(target)?;
    let history = history::open(&path, uin)?;
    let mut chat = Chat::connecting();
    history::install(&mut chat, history)?;
    Ok(chat)
}

/// 真实连接建立后调用：开启本地镜像。失败由调用方写到启动状态里。
pub fn enable(chat: &mut Chat) -> Result<(), String> {
    let dir = data_dir().ok_or("无法定位本地数据目录，可设置 ICA_CPUI_DATA_DIR")?;
    sync::attach(chat, dir);
    Ok(())
}

/// 指定目录开启镜像；仅测试用，隔离到临时目录，生产入口只走 `enable`。
#[cfg(test)]
pub fn enable_at(chat: &mut Chat, dir: PathBuf) {
    sync::attach(chat, dir);
}

/// 镜像一条已通过身份门禁的原始事件。
pub fn on_event(chat: &mut Chat, uin: i64, event: &crate::ica::BridgeEvent) {
    sync::on_event(chat, uin, event);
}

/// 批量删除成功回执：把 ACK 确认删掉的远端 ID 从本账号镜像里移除。
pub fn on_removed(chat: &mut Chat, uin: i64, ids: &[String]) {
    sync::on_removed(chat, uin, ids);
}

/// 每帧在事件分发后同步房间与分组快照。
pub fn sync(chat: &mut Chat) {
    sync::sync(chat);
}
