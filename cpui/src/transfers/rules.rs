//! 下载目录解析与按会话自动下载规则。

use std::env;
use std::path::PathBuf;

use cpui::Ui;
use serde_json::json;

use crate::ica::IcaCommand;
use crate::model::Chat;
use crate::transfers::{RoomDownloadRule, Transfers};

pub fn default_download_dir(chat: &Chat) -> PathBuf {
    resolve_download_dir(&chat.preferences.download_dir)
}

/// 下载目录优先级：自定义目录、环境变量、系统下载目录。
pub fn resolve_download_dir(download_dir: &str) -> PathBuf {
    let custom = download_dir.trim();
    if !custom.is_empty() {
        return PathBuf::from(custom);
    }
    if let Some(dir) = env::var_os("ICA_CPUI_DOWNLOADS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return dir;
    }
    #[cfg(windows)]
    if let Some(profile) = env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(profile).join("Downloads").join("ica-cpui");
    }
    env::temp_dir().join("ica-cpui-downloads")
}

fn rules_path() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("ICA_CPUI_PREFERENCES_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return Some(dir.join("room_downloads.json"));
    }
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    #[cfg(not(windows))]
    let base = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))?;
    Some(base.join("ica-cpui").join("room_downloads.json"))
}

pub fn ensure_rules_loaded(transfers: &mut Transfers) {
    if transfers.rules_loaded {
        return;
    }
    transfers.rules_loaded = true;
    let Some(path) = rules_path() else {
        return;
    };
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    if let Ok(parsed) = serde_json::from_slice::<Vec<(usize, i64, RoomDownloadRule)>>(&bytes) {
        for (acc, rid, rule) in parsed {
            transfers.rules.insert((acc, rid), rule);
        }
    }
}

fn save_rules(transfers: &Transfers) {
    let Some(path) = rules_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let list: Vec<(usize, i64, &RoomDownloadRule)> = transfers
        .rules
        .iter()
        .map(|((a, r), v)| (*a, *r, v))
        .collect();
    if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
        let _ = std::fs::write(path, bytes);
    }
}

pub fn toggle_room_auto_download(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    ensure_rules_loaded(&mut chat.transfers);
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let next = !room.auto_download.unwrap_or(false);
    room.auto_download = Some(next);
    let account = room.account;
    let remote_id = room.remote_id;
    let key = (account, remote_id);
    let rule = chat.transfers.rules.entry(key).or_default();
    rule.auto_download = next;
    if !rule.path.is_empty() {
        room.download_path = Some(rule.path.clone());
    }
    save_rules(&chat.transfers);

    if chat.bridge.is_some() {
        let uid = chat.account_uid(account);
        let _ = chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "setRoomAutoDownload".into(),
                args: vec![json!(remote_id), json!(next)],
                expect_ack: false,
            },
        );
    }
    ui.toast(if next {
        "已开启本会话自动下载文件"
    } else {
        "已关闭本会话自动下载文件"
    });
}

pub fn set_room_download_path(chat: &mut Chat, index: usize, folder: PathBuf) {
    ensure_rules_loaded(&mut chat.transfers);
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let path_str = folder.to_string_lossy().into_owned();
    room.download_path = Some(path_str.clone());
    let account = room.account;
    let remote_id = room.remote_id;
    let key = (account, remote_id);
    let rule = chat.transfers.rules.entry(key).or_default();
    rule.path = path_str.clone();
    save_rules(&chat.transfers);

    if chat.bridge.is_some() {
        let uid = chat.account_uid(account);
        let _ = chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "setRoomAutoDownloadPath".into(),
                args: vec![json!(remote_id), json!(path_str)],
                expect_ack: false,
            },
        );
    }
}
