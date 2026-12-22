//! 注销当前 Bridge 账号：清除该账号在本机的登录凭据与自动连接记录。
//!
//! CPUI 的登录凭据就是 Bridge 配置里每个账号条目的 `private_key`，`enable` 决定是否
//! 自动连接。账号序号只在连接时的配置快照里有效：注销按该账号条目的稳定指纹在当前
//! 文件中精准定位并核验，绝不按当前重新编号的序号去清别人的私钥。

#[cfg(test)]
mod tests;

use cpui::Ui;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

use crate::model::Chat;

const DIALOG: &str = "ica-account-logout";

/// 连接时的配置快照：源文件摘要确认读取期间未被改写，条目指纹按启用顺序对应账号序号。
#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot {
    source: String,
    entries: Vec<String>,
}

/// 注销完成后的去向：还有启用账号就按新配置重连，否则回启动页重新选择配置。
pub enum Restart {
    Reconnect(PathBuf),
    Welcome,
}

/// 账号注销状态：连接成功后只保存配置路径与快照里的条目指纹，不保留私钥原文。
#[derive(Default)]
pub struct Account {
    config: Option<PathBuf>,
    entries: Vec<String>,
    confirming: Option<usize>,
    reset_windows: bool,
}

fn digest(source: &str) -> String {
    hex::encode(Sha256::digest(source.as_bytes()))
}

/// 条目的稳定指纹：只看服务地址与登录私钥，不受条目顺序、显示名或格式影响。
fn fingerprint(entry: &toml::Value) -> Option<String> {
    let table = entry.as_table()?;
    let url = table.get("url")?.as_str()?;
    let key = table.get("private_key")?.as_str()?;
    let mut hasher = Sha256::new();
    // 兼容旧版 ica-cpui 的派生域种子：改名会改变账号指纹，让既有绑定与本地记录失配，必须保持不变。
    hasher.update(b"ica-cpui-bridge-entry-v1");
    hasher.update((url.len() as u64).to_be_bytes());
    hasher.update(url.as_bytes());
    hasher.update((key.len() as u64).to_be_bytes());
    hasher.update(key.as_bytes());
    Some(hex::encode(hasher.finalize()))
}

fn enabled(entry: &toml::Value) -> bool {
    entry
        .get("enable")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true)
}

impl Snapshot {
    /// 从连接时同一份配置源文本生成快照，不再二次读取磁盘。
    pub fn from_source(source: &str) -> Result<Self, &'static str> {
        const INVALID: &str = "Bridge 配置格式无效";
        let table: toml::Table = source.parse().map_err(|_| INVALID)?;
        let bridges = table
            .get("bridges")
            .and_then(toml::Value::as_array)
            .ok_or(INVALID)?;
        let mut entries = Vec::new();
        for entry in bridges {
            entry.as_table().ok_or(INVALID)?;
            if enabled(entry) {
                entries.push(fingerprint(entry).ok_or(INVALID)?);
            }
        }
        Ok(Self {
            source: digest(source),
            entries,
        })
    }
}

/// 读取配置文件并生成连接快照；连接时与 Bridge 读到的同一份内容对应。
#[cfg(test)]
pub fn snapshot(path: &std::path::Path) -> Result<Snapshot, &'static str> {
    let source = fs::read_to_string(path).map_err(|_| "无法读取 Bridge 配置")?;
    Snapshot::from_source(&source)
}

impl Account {
    /// 连接成功后绑定快照：只有磁盘内容仍与快照一致才生效，否则拒绝注销直到重启。
    pub fn bind_snapshot(&mut self, path: PathBuf, snapshot: Result<Snapshot, &'static str>) {
        self.config = None;
        self.entries.clear();
        let Ok(snapshot) = snapshot else {
            return;
        };
        let unchanged =
            fs::read_to_string(&path).is_ok_and(|current| digest(&current) == snapshot.source);
        if unchanged {
            self.config = Some(path);
            self.entries = snapshot.entries;
        }
    }

    /// 连接失败或配置不再可信时解除绑定，注销会拒绝而不是猜测账号。
    pub fn unbind(&mut self) {
        self.config = None;
        self.entries.clear();
    }

    /// 从账号菜单发起注销确认；真正执行要等用户在确认对话框里同意。
    pub fn request_logout(&mut self, account: usize) {
        self.confirming = Some(account);
    }

    /// 连接快照里该账号的条目指纹。
    pub fn fingerprint(&self, account: usize) -> Option<&str> {
        account
            .checked_sub(1)
            .and_then(|index| self.entries.get(index))
            .map(String::as_str)
    }

    /// 账号重建后让宿主在下一次 update 关闭旧账号留下的独立窗口。
    pub fn take_reset_windows(&mut self) -> bool {
        std::mem::take(&mut self.reset_windows)
    }
}

fn clear_source(source: &str, target: &str) -> Result<(String, usize), &'static str> {
    const INVALID: &str = "Bridge 配置格式无效，无法注销";
    let mut table: toml::Table = source.parse().map_err(|_| INVALID)?;
    let bridges = table
        .get_mut("bridges")
        .and_then(toml::Value::as_array_mut)
        .ok_or(INVALID)?;
    let mut matches = Vec::new();
    for (index, entry) in bridges.iter().enumerate() {
        if fingerprint(entry).as_deref() == Some(target) {
            matches.push(index);
        }
    }
    let index = match matches.as_slice() {
        [one] => *one,
        [] => return Err("当前账号在配置中已变更或不存在，请重启后再注销"),
        _ => return Err("配置中存在多个相同凭据的条目，为免误删已取消注销"),
    };
    let remaining = bridges
        .iter()
        .enumerate()
        .filter(|(other, entry)| *other != index && enabled(entry))
        .count();
    let Some(bridge) = bridges[index].as_table_mut() else {
        return Err(INVALID);
    };
    bridge.insert("private_key".into(), toml::Value::String(String::new()));
    bridge.insert("enable".into(), toml::Value::Boolean(false));
    let updated = toml::to_string_pretty(&table).map_err(|_| "无法写回 Bridge 配置")?;
    Ok((updated, remaining))
}

/// 按连接快照的条目指纹清空当前账号私钥并关闭其自动连接；仅测试直接验证纯转换。
#[cfg(test)]
pub fn clear_account(source: &str, target: &str) -> Result<String, &'static str> {
    clear_source(source, target).map(|(updated, _)| updated)
}

/// 改写配置文件完成注销，并在写回前后核验目标凭据已清除、其余账号原样保留。
pub fn logout(path: &std::path::Path, target: &str) -> Result<usize, &'static str> {
    let source = fs::read_to_string(path).map_err(|_| "无法读取 Bridge 配置，账号未注销")?;
    let (updated, remaining) = clear_source(&source, target)?;
    if fs::read_to_string(path).ok().as_deref() != Some(source.as_str()) {
        return Err("Bridge 配置已在外部修改，请稍后重试");
    }
    crate::preferences::config_editor::save_to(path, &updated)
        .map_err(|_| "写回 Bridge 配置失败，账号未注销")?;
    let written =
        fs::read_to_string(path).map_err(|_| "写回后无法复核 Bridge 配置，请重启后确认注销结果")?;
    if written != updated {
        return Err("Bridge 配置在保存后发生变化，请重启后确认注销结果");
    }
    let table: toml::Table = written
        .parse()
        .map_err(|_| "注销后 Bridge 配置无法解析，请检查配置文件")?;
    let still_there = table
        .get("bridges")
        .and_then(toml::Value::as_array)
        .is_some_and(|bridges| {
            bridges
                .iter()
                .any(|entry| fingerprint(entry).as_deref() == Some(target))
        });
    if still_there {
        return Err("注销校验失败：凭据仍留在配置中");
    }
    Ok(remaining)
}

/// 确认并执行注销；返回去向时由宿主落盘草稿并断开旧连接。
pub fn confirm(ui: &mut Ui<'_>, account: &mut Account, chat: &mut Chat) -> Option<Restart> {
    let Some(target) = account.confirming else {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return None;
    };
    // alert_dialog 只绘制已登记的模态，确认框每帧保持打开直到用户选择。
    ui.open_dialog(DIALOG);
    let label = chat.bridge.as_ref().map_or_else(
        || format!("账号 {target}"),
        |bridge| {
            let name = bridge.account_label(target);
            if name.is_empty() {
                format!("账号 {target}")
            } else {
                name
            }
        },
    );
    let title = format!("注销账号「{label}」？");
    let confirmed = ui
        .alert_dialog(DIALOG, title)
        .description(
            "将清除该账号在本机的登录凭据并取消自动连接，其他账号不受影响。注销后会断开当前连接，并按剩余配置重新连接其余账号。",
        )
        .cancel("取消")
        .confirm("注销账号")
        .danger()
        .confirmed();
    if !confirmed {
        if !ui.is_dialog_open(DIALOG) {
            account.confirming = None;
        }
        return None;
    }
    account.confirming = None;
    let Some(path) = account.config.clone() else {
        ui.toast("未找到当前 Bridge 配置文件，无法注销").warning();
        return None;
    };
    let Some(fingerprint) = account.fingerprint(target).map(str::to_owned) else {
        ui.toast("当前账号未绑定配置快照，请重启后再注销").warning();
        return None;
    };
    // 偏好与注销共用同一文件。先保存查看器；注销会读取最新磁盘文本，并再次按指纹定位。
    // 发生外部修改时查看器保留原有拒写策略，不影响注销本身的独立校验。
    chat.viewer.persist_observed_window(&mut chat.preferences);
    match logout(&path, &fingerprint) {
        Ok(0) => {
            account.unbind();
            account.reset_windows = true;
            ui.toast("已注销最后一个账号，请重新选择配置").success();
            Some(Restart::Welcome)
        }
        Ok(_) => {
            account.reset_windows = true;
            ui.toast("已注销该账号，正在重新连接其余账号").success();
            Some(Restart::Reconnect(path))
        }
        Err(error) => {
            ui.toast(error).warning();
            None
        }
    }
}
