//! 群助手：notifyMode=2 的群聊折叠成一组，只有提及才浮出；展开状态按账号键保存。

use std::collections::BTreeMap;
use std::{env, fs, io::Write, path::Path, path::PathBuf};

use cpui::Ui;

use crate::groups::Filter;
use crate::model::{Chat, Room};
use crate::preferences::Reading;
use crate::shell::manage;

/// 群助手展开状态文件；只保存账号键到是否展开的映射，与分组文件互不影响。
pub const STATE_FILE: &str = "assistant.json";

/// 折叠状态的内存缓存；第一次用到时从账号状态文件读入。
#[derive(Default)]
pub struct State {
    loaded: bool,
    entries: BTreeMap<String, bool>,
}

impl State {
    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.entries = read_state(state_directory().as_deref());
    }

    fn expanded(&mut self, key: &str) -> bool {
        self.ensure_loaded();
        self.entries.get(key).copied().unwrap_or(false)
    }
}

/// 只有群聊且通知模式为 2（仅提及）才收进群助手。
pub fn is_assistant(room: &Room) -> bool {
    room.group && room.notify_mode == 2
}

/// 仅提及（notifyMode=2）的群聊只让 @我 与未被静音统计的 @全体 浮出提醒和未读计数。
/// 与原版 shouldNotifyIncoming/shouldIncludeUnreadRoom 的 QQ 模式一致。
pub fn mentions(room: &Room, mute_all: bool) -> bool {
    room.unread > 0 && (room.at_me || (room.at_all && !mute_all))
}

/// 屏蔽（notifyMode=3）的群聊既不提醒也不计入未读。
pub fn blocked(room: &Room) -> bool {
    room.group && room.notify_mode == 3
}

/// 列表徽标、导航栏、托盘与桌面提醒共用的未读计数口径：
/// 屏蔽不计数；仅提及只认 @我 与未被静音的 @全体；其余沿用提醒级别与 @ 例外。
pub fn counts_unread(room: &Room, reading: Reading) -> bool {
    if room.hidden || room.unread == 0 || blocked(room) {
        return false;
    }
    if is_assistant(room) {
        return mentions(room, reading.mute_all);
    }
    room.priority >= reading.notify_level || room.at_me || (room.at_all && !reading.mute_all)
}

/// 会话状态目录沿用分组状态的位置：`ICA_CPUI_GROUPS_DIR` 的上一级，或系统数据目录的 `ica-cpui`。
pub fn state_directory() -> Option<PathBuf> {
    let path = |name: &str| {
        env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = path("ICA_CPUI_GROUPS_DIR") {
        return dir
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf);
    }
    if cfg!(test) {
        return None;
    }
    #[cfg(windows)]
    let base = path("LOCALAPPDATA")?;
    #[cfg(not(windows))]
    let base = path("XDG_DATA_HOME").or_else(|| path("HOME").map(|p| p.join(".local/share")))?;
    Some(base.join("ica-cpui"))
}

/// 读不到或格式损坏都退回空表（全部折叠），不阻断会话列表。
pub fn read_state(dir: Option<&Path>) -> BTreeMap<String, bool> {
    let Some(dir) = dir else {
        return BTreeMap::new();
    };
    fs::read(dir.join(STATE_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// 同目录临时文件写完再改名，写失败保留旧文件。
pub fn write_state(dir: Option<&Path>, state: &BTreeMap<String, bool>) -> Result<(), String> {
    let Some(dir) = dir else {
        return Ok(());
    };
    let data = serde_json::to_vec(state).map_err(|_| "无法编码群助手状态")?;
    fs::create_dir_all(dir).map_err(|_| "无法创建群助手状态目录")?;
    let path = dir.join(STATE_FILE);
    let temp = path.with_extension(format!("as-{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp).map_err(|_| "无法创建群助手状态临时文件")?;
    let written = file.write_all(&data).and_then(|()| file.sync_all());
    drop(file);
    if written.and_then(|()| fs::rename(&temp, &path)).is_err() {
        let _ = fs::remove_file(temp);
        return Err("保存群助手状态失败，已保留原状态".into());
    }
    Ok(())
}

/// 当前账号的群助手是否展开；没有保存过时默认折叠。
pub fn expanded(chat: &mut Chat, account: usize) -> bool {
    let key = manage::room_key(&chat.groups, chat, account);
    chat.shell.assistant.expanded(&key)
}

/// 切换展开状态：绑定过分组文件的账号先落盘成功再更新内存，离线或回退键只留在本次运行。
pub fn toggle(ui: &mut Ui<'_>, chat: &mut Chat, account: usize, expanded: bool) {
    let key = manage::room_key(&chat.groups, chat, account);
    chat.shell.assistant.ensure_loaded();
    if chat.groups.local_key(account).is_none() {
        chat.shell.assistant.entries.insert(key, expanded);
        return;
    }
    let mut next = chat.shell.assistant.entries.clone();
    next.insert(key, expanded);
    match write_state(state_directory().as_deref(), &next) {
        Ok(()) => chat.shell.assistant.entries = next,
        Err(error) => {
            ui.toast(error).warning();
        }
    }
}

/// 导航栏未读：忽略等待移除的会话；群助手只有提及才计数，屏蔽的会话从不计数。
pub fn unread(chat: &Chat, account: usize, filter: Filter, reading: Reading) -> usize {
    if chat.groups.disable_chat_group_dot {
        return 0;
    }
    // 没有群助手、屏蔽会话或等待移除的会话时沿用分组模块的统一计数。
    let special = chat.rooms.iter().any(|room| {
        room.account == account
            && (is_assistant(room) || blocked(room) || chat.shell.navigation.removing(room))
    });
    if !special {
        return chat.groups.unread(account, &chat.rooms, filter, reading);
    }
    let custom = chat.groups.custom(account);
    let selected = |room: &Room| match filter {
        Filter::All => true,
        Filter::Group => room.group,
        Filter::Private => !room.group,
        Filter::Custom(i) => custom.get(i).is_some_and(|group| {
            (group.include_all_personal && !room.group) || group.rooms.contains(&room.remote_id)
        }),
    };
    chat.rooms
        .iter()
        .filter(|room| {
            room.account == account
                && selected(room)
                && !chat.shell.navigation.removing(room)
                && counts_unread(room, reading)
        })
        .fold(0usize, |total, room| {
            total.saturating_add(if chat.groups.count_messages {
                room.unread
            } else {
                1
            })
        })
}
