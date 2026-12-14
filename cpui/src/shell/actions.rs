//! 主窗与独立窗共用会话菜单。菜单定位用本地稳定键，协议目标由 Chat 核验后构造。

use cpui::{IconName, Ui, Window};

use crate::ica::IcaCommand;
use crate::model::{Chat, Room};
use crate::{directory, gallery, lookup, transfers, windows};

fn group_tools(tr: &crate::i18n::Text) -> [(&'static str, IconName, Action); 4] {
    use directory::GroupTab;
    [
        (
            tr.group_notices,
            IconName::VolumeHigh,
            Action::Tab(GroupTab::Notices),
        ),
        (
            tr.group_files,
            IconName::Folder,
            Action::Tab(GroupTab::Files),
        ),
        (tr.group_album, IconName::Image, Action::Album),
        (
            tr.group_essence,
            IconName::MessageSquare,
            Action::Tab(GroupTab::Essence),
        ),
    ]
}

fn inline_tools(ui: &Ui<'_>) -> bool {
    let width = ui.window_size().0;
    if ui.window() == Window::MAIN && width >= 720. {
        width >= 880.
    } else {
        width >= 570.
    }
}

pub fn options(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let tr = crate::i18n::text(ui);
    if chat.rooms[index].group && inline_tools(ui) {
        for (label, icon, action) in group_tools(tr) {
            let tip = if matches!(action, Action::Album) && chat.bridge.is_some() {
                tr.group_album_hint
            } else {
                label
            };
            let clicked = ui.key(("group-tool", chat.rooms[index].id, label), |ui| {
                let button = ui.button(label).ghost().icon(icon).icon_only().tooltip(tip);
                button.clicked()
            });
            if clicked {
                apply(ui, chat, index, action);
            }
        }
    }
    let room = &chat.rooms[index];
    let trigger = ui.key(("room-tools", room.account, room.id), |ui| {
        ui.button("会话选项")
            .icon(IconName::More)
            .ghost()
            .icon_only()
            .tooltip("会话选项")
            .response()
    });
    let action = ui
        .dropdown_menu(&trigger)
        .children(|ui| {
            menu(
                ui,
                &chat.rooms[index],
                false,
                chat.shell.navigation.quick(&chat.rooms[index]),
            )
        })
        .flatten();
    if let Some(action) = action {
        apply(ui, chat, index, action);
    }
}

/// 前台贴底和用户显式已读共用。远端清零请求进入当前连接后才推进本地水位。
pub fn mark_read(chat: &mut Chat, index: usize) -> Result<(), &'static str> {
    let room = chat.rooms.get(index).ok_or("会话已失效")?;
    if room.unread == 0 && !room.manual_unread {
        return Ok(());
    }
    let online = chat.bridge.is_some();
    if online {
        chat.dispatch(index, |room_id| IcaCommand::ClearRoomUnread { room_id })?;
    }
    let room = &mut chat.rooms[index];
    room.read_through_ms = room.read_through_ms.max(room.activity_ms);
    room.manual_unread = false;
    room.unread = 0;
    room.at_me = false;
    room.at_all = false;
    if online
        && let Some(last) = room
            .messages
            .iter()
            .rev()
            .find(|m| !m.system && !m.remote_id.is_empty())
    {
        let message_id = last.remote_id.clone();
        chat.dispatch(index, |room_id| IcaCommand::ReportRead {
            room_id,
            message_id,
        })?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub enum Action {
    Open,
    Detached,
    Details,
    Tab(directory::GroupTab),
    Album,
    Search,
    Tools,
    Gallery,
    Transfers,
    UnreadPosition,
    Pin,
    Mute,
    /// 会话提醒级别 1–5，与 Electron 的「优先级」同义。
    Priority(u8),
    Read,
    Hide,
    Remove,
    CopyName,
    CopyId,
    Quick,
}

pub fn menu(ui: &mut Ui<'_>, room: &Room, context: bool, quick: bool) -> Option<Action> {
    let mut result = None;
    let mut picked_priority = None;
    let mut item = |ui: &mut Ui<'_>, label: &str, icon, action| {
        if ui.menu_item(label).icon(icon).clicked() {
            result = Some(action);
        }
    };
    if context {
        item(
            ui,
            "在独立窗口打开",
            IconName::ExternalLink,
            Action::Detached,
        );
        item(ui, "搜索聊天记录", IconName::Search, Action::Search);
    }
    if room.group && !context && !inline_tools(ui) {
        for (label, icon, action) in group_tools(crate::i18n::text(ui)) {
            item(ui, label, icon, action);
        }
        ui.menu_separator();
    }
    item(ui, "高级检索与漫游", IconName::Search, Action::Tools);
    item(ui, "会话相册", IconName::Image, Action::Gallery);
    item(
        ui,
        "文件传输与自动下载",
        IconName::Download,
        Action::Transfers,
    );
    if !context {
        item(
            ui,
            if room.group {
                "群资料与成员"
            } else {
                "好友资料"
            },
            IconName::Info,
            Action::Details,
        );
    }
    if room.unread > 0 && !room.manual_unread {
        item(
            ui,
            "定位首条未读",
            IconName::ArrowUp,
            Action::UnreadPosition,
        );
    }
    ui.menu_separator();
    item(
        ui,
        if room.pinned {
            "取消置顶"
        } else {
            "置顶"
        },
        IconName::Pin,
        Action::Pin,
    );
    item(
        ui,
        if room.muted {
            "取消免打扰"
        } else {
            "消息免打扰"
        },
        if room.muted {
            IconName::Bell
        } else {
            IconName::BellOff
        },
        Action::Mute,
    );
    // 1–5 级与 Electron 的「优先级」一致。这里只记下点选，菜单关闭后统一派发，
    // 打开菜单或展开子菜单都不发送任何命令。
    ui.submenu("提醒级别").icon(IconName::Bell).children(|ui| {
        ui.menu_label("1–5 级，数字越大越优先");
        for level in 1..=5u8 {
            if ui
                .menu_item(format!("{level} 级"))
                .when(room.priority == level, |item| item.icon(IconName::Check))
                .clicked()
            {
                picked_priority = Some(level);
            }
        }
    });
    item(
        ui,
        if room.unread > 0 {
            "标为已读"
        } else {
            "标为未读"
        },
        IconName::Mail,
        Action::Read,
    );
    item(
        ui,
        if room.hidden {
            "恢复会话"
        } else {
            "隐藏会话"
        },
        if room.hidden {
            IconName::Eye
        } else {
            IconName::EyeOff
        },
        Action::Hide,
    );
    if ui.window() == Window::MAIN {
        item(
            ui,
            if quick {
                "移出快捷会话"
            } else {
                "加入快捷会话"
            },
            IconName::Bookmark,
            Action::Quick,
        );
    }
    ui.submenu("复制").icon(IconName::Copy).children(|ui| {
        if ui.menu_item("复制名称").clicked() {
            result = Some(Action::CopyName);
        }
        if room.remote_id != 0 && ui.menu_item("复制 ID").clicked() {
            result = Some(Action::CopyId);
        }
    });
    if ui.window() == Window::MAIN
        && ui
            .menu_item("移除会话")
            .icon(IconName::Trash)
            .danger()
            .clicked()
    {
        result = Some(Action::Remove);
    }
    if let Some(level) = picked_priority {
        result = Some(Action::Priority(level));
    }
    result
}

pub fn apply(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, action: Action) {
    if let Err(error) = execute(ui, chat, index, action) {
        ui.toast(error).warning();
    }
    ui.request_repaint();
}

fn execute(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    action: Action,
) -> Result<(), &'static str> {
    let room = chat.rooms.get(index).ok_or("会话已失效")?;
    let connected = chat.bridge.is_some();
    match action {
        Action::Open | Action::Search | Action::Gallery | Action::UnreadPosition => {
            if ui.window() == Window::MAIN {
                chat.shell
                    .navigation
                    .visit(&chat.rooms[chat.selected], room);
                chat.shell.list_open = false;
                chat.select(index);
                if windows::detached(ui, chat) {
                    windows::open(ui, chat);
                }
            }
            match action {
                Action::Search => lookup::open(chat, index),
                Action::Gallery => gallery::open(chat, index),
                Action::UnreadPosition => lookup::unread(chat, index),
                _ => {}
            }
        }
        Action::Tools => lookup::open_tools(ui, chat, index, lookup::Tab::Room),
        Action::Transfers => transfers::open_manager(chat),
        Action::Quick => chat.shell.navigation.toggle(ui, &chat.rooms[index]),
        Action::Detached => {
            chat.fetch(index, false);
            windows::open_at(ui, chat, index);
        }
        Action::Details => directory::details(ui, chat, index),
        Action::Tab(tab) => directory::open_tab(ui, chat, index, tab),
        Action::Album => {
            if !connected {
                gallery::open(chat, index);
            } else if room.group
                && room.remote_id < 0
                && windows::index(chat, ui.window()) == Some(index)
            {
                // 与 Electron 群相册使用同一个官方页面，浏览器自行登录。
                let url = reqwest::Url::parse(&format!(
                    "https://h5.qzone.qq.com/groupphoto/album?inqq=1&groupId={}",
                    room.remote_id.unsigned_abs()
                ))
                .map_err(|_| "群相册地址无效")?;
                crate::history::launch_browser(&url).map_err(|_| "无法启动浏览器")?;
            }
        }
        Action::Pin => {
            let pin = !room.pinned;
            if connected {
                chat.dispatch(index, |room_id| IcaCommand::PinRoom { room_id, pin })?;
                ui.toast("已请求更新置顶状态");
            } else {
                chat.rooms[index].pinned = pin;
            }
        }
        Action::Mute => {
            let muted = !room.muted;
            let priority = if muted { 1 } else { 3 };
            if connected {
                chat.dispatch(index, |room_id| IcaCommand::SetRoomPriority {
                    room_id,
                    priority,
                })?;
                ui.toast("已请求更新通知级别");
            } else {
                let room = &mut chat.rooms[index];
                room.muted = muted;
                room.priority = priority;
            }
        }
        Action::Priority(level) => {
            if !(1..=5).contains(&level) {
                return Err("提醒级别无效");
            }
            if room.priority == level {
                return Ok(());
            }
            if connected {
                // 与快捷免打扰一致：只提交命令，界面等 Bridge 回包后再改；
                // 派发失败时保留原来的级别。
                chat.dispatch(index, |room_id| IcaCommand::SetRoomPriority {
                    room_id,
                    priority: level,
                })?;
                ui.toast("已请求更新提醒级别");
            } else {
                let room = &mut chat.rooms[index];
                room.priority = level;
                // 与 Bridge 回包同一判定（bridge/events.rs 里 priority < 3 视为免打扰），
                // 同步后图标不会跳变。
                room.muted = level < 3;
            }
        }
        Action::Read if room.unread > 0 => mark_read(chat, index)?,
        Action::Read => {
            chat.rooms[index].manual_unread = true;
            chat.rooms[index].unread = 1;
        }
        Action::Hide => {
            let hide = !room.hidden;
            chat.rooms[index].hidden = hide;
            ui.toast(if hide {
                "本次运行已隐藏，可在会话列表恢复"
            } else {
                "已恢复会话"
            });
        }
        Action::CopyName => ui.copy_text(&room.name),
        Action::CopyId => ui.copy_text(room.remote_id.unsigned_abs().to_string()),
        Action::Remove => {
            can_remove(ui, chat, index)?;
            chat.shell.removing = Some((room.account, room.id, room.remote_id));
            ui.open_dialog("remove-chat");
        }
    }
    Ok(())
}

fn can_remove(ui: &Ui<'_>, chat: &Chat, index: usize) -> Result<(), &'static str> {
    let room = &chat.rooms[index];
    if room.account != chat.room().account {
        return Err("当前账号已切换，请重新操作");
    }
    if windows::is_open(ui, room.id) {
        return Err("请先收回该会话的独立窗口");
    }
    if !room.draft.is_empty() || room.reply.is_some() {
        return Err("会话中有未发送的内容，请先处理草稿或回复");
    }
    if !chat
        .rooms
        .iter()
        .any(|r| r.account == room.account && r.id != room.id && !r.hidden)
    {
        return Err("请至少保留一个可见会话，可改用隐藏");
    }
    Ok(())
}

pub fn confirm_remove(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(key) = chat.shell.removing else {
        return;
    };
    let Some(index) = chat
        .rooms
        .iter()
        .position(|r| (r.account, r.id, r.remote_id) == key)
    else {
        ui.close_dialog("remove-chat");
        chat.shell.removing = None;
        return;
    };
    let room = &chat.rooms[index];
    let title = format!("移除会话“{}”？", room.name);
    let explanation = if chat.bridge.is_some() {
        "将从 Bridge 会话列表移除，不会退群或删除好友。"
    } else {
        "将从本次演示移除会话及其消息，不会退群或删除好友。"
    };
    let confirmed = ui
        .alert_dialog("remove-chat", title)
        .description(explanation)
        .cancel("取消")
        .confirm("确认移除")
        .danger()
        .confirmed();
    if !confirmed {
        if !ui.is_dialog_open("remove-chat") {
            chat.shell.removing = None;
        }
        return;
    }
    chat.shell.removing = None;
    if let Err(error) = can_remove(ui, chat, index) {
        ui.toast(error).warning();
        return;
    }
    if chat.bridge.is_some() {
        match chat.dispatch(index, IcaCommand::RemoveChat) {
            Ok(()) => {
                ui.toast("已请求移除会话，等待同步");
            }
            Err(error) => {
                ui.toast(error).warning();
            }
        }
        return;
    }
    let active = chat.room().id;
    chat.rooms.remove(index);
    if active == key.1 {
        chat.selected = chat
            .rooms
            .iter()
            .position(|r| r.account == key.0 && !r.hidden)
            .expect("已校验可见会话");
        chat.focus_composer = false;
        ui.clear_focus();
    } else if index < chat.selected {
        chat.selected -= 1;
    }
    ui.request_repaint();
}

/// 只消费本账号、当前仍存在的会话命令，不向界面转发服务端原始错误信息。
pub fn event(chat: &mut Chat, account: usize, event: &crate::ica::BridgeEvent) {
    let crate::ica::BridgeEventKind::CommandFailed(payload) = &event.kind else {
        return;
    };
    let data = payload.get(0).unwrap_or(payload);
    let Some(remote) = data["roomId"].as_i64() else {
        return;
    };
    let Some(room) = chat
        .rooms
        .iter()
        .find(|room| room.account == account && room.remote_id == remote)
    else {
        return;
    };
    let operation = match data["kind"].as_str() {
        Some("pinRoom") => "更新置顶状态",
        Some("setRoomPriority") => "修改通知级别",
        Some("clearRoomUnread") => "同步已读状态",
        Some("removeChat") => "移除会话",
        _ => return,
    };
    chat.status = format!(
        "账号 {account} · {}：{operation}失败，请重新同步后再试",
        room.name
    );
}
