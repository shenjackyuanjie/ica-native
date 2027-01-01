//! 本地历史库（A07 只读离线历史 / G14 Bridge 同步本地数据库）。
//!
//! - 镜像默认关闭。启用后，按已确认的账号将房间、分组快照和收到的消息事件写入
//!   `<数据目录>/databases/<uin>.db`。已拉取的历史页也会写入，但镜像不会主动补拉全量历史。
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
pub use sync::{Changes, RoomMirror};

/// 挂在 `Chat` 上的本地库状态；默认全空，测试与离线演示不读写用户目录。
#[derive(Default)]
pub struct Storage {
    /// 只读离线历史（A07）。
    pub local: Option<History>,
    /// Bridge 实时事件镜像（G14）。
    pub mirror: Option<sync::Mirror>,
}

/// 本地历史库根目录：统一数据根下的 `data/`，旧 `ICA_CPUI_DATA_DIR` 仍可直接覆盖。
pub fn data_dir() -> Option<PathBuf> {
    ica_config::paths::DataPaths::current()
        .data_dir()
        .map(Path::to_path_buf)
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
    let dir = data_dir().ok_or("无法定位本地历史数据目录（可设置 ICA_NATIVE_DATA_DIR）")?;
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

/// 启动时恢复已保存的镜像偏好，或在连接期间应用新偏好时调用。
/// 此处只确定数据目录并挂接镜像；各账号的数据库连接在首次写入时按需打开，
/// 因此返回成功不表示已创建数据库文件。
pub fn enable(chat: &mut Chat) -> Result<(), String> {
    let dir = data_dir().ok_or("无法定位本地数据目录，可设置 ICA_NATIVE_DATA_DIR")?;
    sync::attach(chat, dir);
    Ok(())
}

/// 关闭实时镜像并释放账号 SQLite 连接；离线只读历史不受影响。
pub fn disable(chat: &mut Chat) {
    chat.storage.mirror = None;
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

/// 统一解析后的消息补丁：按账号镜像到自己的库，保留旧列并遵守墓碑/乱序规则。
pub fn on_renewal(chat: &mut Chat, renewal: &crate::bridge::patch::Renewal) {
    sync::on_renewal(chat, renewal);
}

/// 批量删除成功回执：把 ACK 确认删掉的远端 ID 从本账号镜像里移除。
pub fn on_removed(chat: &mut Chat, uin: i64, room: i64, ids: &[String]) {
    sync::on_removed(chat, uin, room, ids);
}

/// 本地隐藏/恢复/撤回标记同步到镜像库；失败写入状态栏，不回滚 Bridge 操作。
pub fn mark_local(chat: &mut Chat, account: usize, room: i64, id: &str, event: &str) {
    let Some(uin) = chat.account_uid(account) else {
        return;
    };
    if let Err(error) = sync::on_local_mark(chat, uin, room, id, event) {
        chat.status = format!("本地历史同步失败：{error}");
    }
}

/// 事件分发或退出后只刷新已标脏的行。
pub fn sync(chat: &mut Chat) {
    sync::sync(chat);
}
