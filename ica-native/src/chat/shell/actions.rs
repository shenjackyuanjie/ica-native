//! 主窗与独立窗共用会话菜单。菜单定位用本地稳定键，协议目标由 Chat 核验后构造。

use cpui::{IconName, Ui, Window};

use crate::chat::shell::manage::Pending;
use crate::ica::IcaCommand;
use crate::model::{Chat, Room};
use crate::{app::windows, chat::lookup, directory, media::gallery, media::transfers};

/// 消息通知四档。Bridge 的 RoomNotifyMode 只有 1 提醒 / 2 群助手 / 3 屏蔽 / 4 接收不提醒，
/// 这里按日常说法映射：全部提醒=1、仅提及=2（群里只进群助手）、免打扰=4、屏蔽=3。
pub const NOTIFY_MODES: [(u8, &str); 4] =
    [(1, "全部提醒"), (2, "仅提及"), (4, "免打扰"), (3, "屏蔽")];

/// 私聊协议只区分提醒与不提醒，其余两档由 Bridge 归并为不提醒。
pub const PRIVATE_NOTIFY_MODES: [(u8, &str); 2] = [(1, "全部提醒"), (4, "免打扰")];

fn group_web_url(action: Action, group_id: i64) -> Option<(&'static str, String)> {
    let group_id = group_id.unsigned_abs();
    match action {
        Action::GroupHomework => Some((
            "group_homework",
            format!("https://qun.qq.com/homework/p/features/#?gid={group_id}"),
        )),
        Action::GroupLuckyWord => Some((
            "group_lucky_word",
            format!("https://qun.qq.com/v2/luckyword/index?qunid={group_id}"),
        )),
        Action::GroupActiveData => Some((
            "group_active_data",
            format!("https://qun.qq.com/m/qun/activedata/active.html?gc={group_id}"),
        )),
        Action::GroupMemberManageNew => Some((
            "group_member_manage_new",
            format!("https://qun.qq.com/manage.html#/member-manage/base-manage?gc={group_id}"),
        )),
        Action::GroupMemberManageOld => Some((
            "group_member_manage_old",
            format!("https://qun.qq.com/member.html#gid={group_id}"),
        )),
        _ => None,
    }
}

fn open_group_web(ui: &mut Ui<'_>, room: &Room, action: Action) -> Result<(), &'static str> {
    if !room.group || room.remote_id >= 0 {
        return Err("该功能仅适用于群聊");
    }
    let Some((title_key, address)) = group_web_url(action, room.remote_id) else {
        return Err("群网页功能无效");
    };
    let tr = crate::app::i18n::text(ui);
    let title = match title_key {
        "group_homework" => tr.group_homework,
        "group_lucky_word" => tr.group_lucky_word,
        "group_active_data" => tr.group_active_data,
        "group_member_manage_new" => tr.group_member_manage_new,
        "group_member_manage_old" => tr.group_member_manage_old,
        _ => return Err("群网页功能无效"),
    };
    let url = reqwest::Url::parse(&address).map_err(|_| "群网页地址无效")?;
    crate::chat::history::launch_browser(&url).map_err(|_| "无法启动浏览器")?;
    ui.toast(tr.group_browser_opened.replace("{}", title))
        .success();
    Ok(())
}

fn group_tools(tr: &crate::app::i18n::Text) -> [(&'static str, IconName, Action); 4] {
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

/// 群工具只在当前聊天栏能稳定容纳它们时内联；可用宽度不足 620px 时统一收进菜单，
/// 避免主窗会话列表、独立窗边距或长群名把标题栏挤到临界状态。
const INLINE_TOOLS_WIDTH: f32 = 620.;

#[derive(Clone, Copy)]
enum InlineToolsMode {
    /// 由当前 CPUI 窗口宽度决定，供列表菜单等没有标题栏上下文的入口使用。
    Window,
    /// 由调用方测得的标题栏宽度决定。
    Width(f32),
    /// 主窗进入窄布局后固定收进菜单，避免响应断点前后反复切换标题栏结构。
    Hidden,
}

/// 按标题栏实际可用宽度判定是否把群工具直接放进标题栏。
pub fn inline_tools_for(width: f32) -> bool {
    width >= INLINE_TOOLS_WIDTH
}

fn inline_tools(ui: &Ui<'_>) -> bool {
    inline_tools_for(ui.window_size().0)
}

fn inline_tools_mode(ui: &Ui<'_>, mode: InlineToolsMode) -> bool {
    match mode {
        InlineToolsMode::Window => inline_tools(ui),
        InlineToolsMode::Width(width) => inline_tools_for(width),
        InlineToolsMode::Hidden => false,
    }
}

/// 列表右键菜单里的快捷状态：按当前连接的账号键判断，不认列表下标。
pub fn is_quick(chat: &Chat, room: &Room) -> bool {
    let key = crate::chat::shell::manage::room_key(&chat.groups, chat, room.account);
    chat.shell.navigation.quick(&key, room.remote_id)
}

/// 在标题栏已经测得聊天栏宽度时复用同一菜单逻辑，避免把整个窗口宽度误当成正文宽度。
///
/// 主窗进入窄布局时传入 `allow_inline = false`，即使窗口本身仍有足够空间也保持
/// 「会话选项」入口，避免 720px 响应断点前后反复切换标题栏结构。
pub fn options_at_width(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    width: f32,
    allow_inline: bool,
) {
    chat.shell.navigation.ensure_loaded(&chat.groups);
    let tr = crate::app::i18n::text(ui);
    let mode = if allow_inline {
        InlineToolsMode::Width(width)
    } else {
        InlineToolsMode::Hidden
    };
    let inline = inline_tools_mode(ui, mode);
    if chat.rooms[index].group && inline {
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
    let key = crate::chat::shell::manage::room_key(&chat.groups, chat, chat.rooms[index].account);
    let quick = chat
        .shell
        .navigation
        .quick(&key, chat.rooms[index].remote_id);
    let action = ui
        .dropdown_menu(&trigger)
        .children(|ui| menu_inner(ui, &chat.rooms[index], false, quick, false, mode))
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
    room.unread_request = None;
    room.unread = 0;
    room.mirror.read();
    room.at_me = false;
    room.at_all = false;
    room.mention_target = None;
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

/// 忽略会话：Bridge 会把它移出会话列表并停止投递，本机同步隐藏、清掉未读。
/// 忽略名单只记在本次运行里，恢复入口在「会话管理」菜单。
pub fn ignore(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) -> Result<(), &'static str> {
    if chat.is_read_only() {
        return Err("只读历史库不能忽略会话");
    }
    let room = chat.rooms.get(index).ok_or("会话已失效")?;
    let account = room.account;
    let remote = room.remote_id;
    let name = room.name.clone();
    if chat.bridge.is_some() {
        chat.dispatch(index, |room_id| IcaCommand::IgnoreChat {
            room_id,
            room_name: name.clone(),
        })?;
        ui.toast("已请求忽略该会话，等待 Bridge 移出列表");
    } else {
        ui.toast("离线演示：已在本机隐藏该会话");
    }
    chat.shell.navigation.ignore(account, remote, name);
    let room = &mut chat.rooms[index];
    room.hidden = true;
    room.manual_unread = false;
    room.unread = 0;
    room.mirror.read();
    Ok(())
}

/// 恢复被忽略的会话：让 Bridge 停止忽略，本机同步取消隐藏；会话若已被移出列表，
/// 等下一次消息或列表下发再出现。
/// 从群消息发言人菜单屏蔽用户；Bridge 的忽略名单按 ID 统一作用于该用户的消息。
pub fn ignore_sender(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    sender_id: i64,
    sender_name: &str,
) -> Result<(), &'static str> {
    if chat.is_read_only() {
        return Err(crate::app::i18n::text(ui).chat_ignore_sender_read_only);
    }
    let room = chat.rooms.get(index).ok_or("会话已失效")?;
    if !room.group
        || sender_id <= 0
        || sender_id == chat.account_uid(room.account).unwrap_or_default()
    {
        return Err(crate::app::i18n::text(ui).chat_ignore_sender_invalid);
    }
    let account = room.account;
    if chat.bridge.is_some() {
        chat.dispatch(index, |_| IcaCommand::IgnoreChat {
            room_id: sender_id,
            room_name: sender_name.to_owned(),
        })?;
        ui.toast(crate::app::i18n::text(ui).chat_ignore_sender_requested);
    } else {
        ui.toast(crate::app::i18n::text(ui).chat_ignore_sender_demo);
    }
    chat.shell
        .navigation
        .ignore(account, sender_id, sender_name.to_owned());
    Ok(())
}

pub fn unignore(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    account: usize,
    remote: i64,
) -> Result<(), &'static str> {
    if chat.is_read_only() {
        return Err("只读历史库不能修改忽略名单");
    }
    if chat.bridge.is_some() {
        chat.dispatch_account(account, IcaCommand::RemoveIgnoredChat(remote))?;
        ui.toast("已请求恢复该会话");
    } else {
        ui.toast("已恢复该会话");
    }
    chat.shell.navigation.unignore(account, remote);
    if let Some(index) = chat
        .rooms
        .iter()
        .position(|r| r.account == account && r.remote_id == remote)
    {
        chat.rooms[index].hidden = false;
    }
    Ok(())
}

pub fn can_sync(chat: &Chat, account: usize) -> bool {
    chat.bridge
        .as_ref()
        .is_some_and(|bridge| bridge.capabilities(account).sync_notification_settings)
}

/// 只请求服务端执行同步，房间变化由权威推送驱动。
pub fn sync_notifications(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    account: usize,
) -> Result<(), &'static str> {
    if chat.room().account != account {
        return Err("当前账号已切换，请重新操作");
    }
    let Some(bridge) = chat.bridge.as_ref() else {
        return Err("离线演示不支持同步 QQ 通知设置");
    };
    if chat.shell.navigation.is_syncing(account) {
        return Err("正在同步 QQ 通知设置，请稍候");
    }
    if !can_sync(chat, account) {
        return Err("当前 Bridge 不支持同步 QQ 通知设置");
    }
    let request = chat
        .shell
        .navigation
        .request(account, bridge.generation(account));
    chat.dispatch_account(
        account,
        IcaCommand::SocketApiCallTracked {
            request_id: request.request_id,
            event: "syncNotificationSettings".into(),
            args: Vec::new(),
            expect_ack: true,
        },
    )?;
    chat.shell.navigation.syncing.push(request);
    chat.status = format!("账号 {account} · 正在同步 QQ 通知设置…");
    ui.toast("已请求同步 QQ 通知设置");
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
    ForwardById,
    Gallery,
    GroupHomework,
    GroupLuckyWord,
    GroupActiveData,
    GroupMemberManageNew,
    GroupMemberManageOld,
    Transfers,
    UnreadPosition,
    Pin,
    Mute,
    /// 会话提醒级别 1–5，与 Electron 的「优先级」同义。
    Priority(u8),
    /// 消息通知模式，写进 Bridge 的 notifyMode。
    NotifyMode(u8),
    /// 忽略会话：Bridge 移出列表并停止投递。
    Ignore,
    Read,
    Hide,
    Remove,
    CopyName,
    CopyId,
    Noticer,
    Quick,
}

pub fn menu(ui: &mut Ui<'_>, room: &Room, context: bool, quick: bool) -> Option<Action> {
    menu_inner(ui, room, context, quick, false, InlineToolsMode::Window)
}

/// 顶栏当前会话菜单：同时提供列表右键的窗口/检索入口、群工具和会话资料。
pub fn topbar_menu(ui: &mut Ui<'_>, room: &Room, quick: bool) -> Option<Action> {
    menu_inner(ui, room, true, quick, true, InlineToolsMode::Window)
}

fn menu_inner(
    ui: &mut Ui<'_>,
    room: &Room,
    context: bool,
    quick: bool,
    topbar: bool,
    inline_mode: InlineToolsMode,
) -> Option<Action> {
    let mut result = None;
    let mut picked_priority = None;
    let mut picked_mode = None;
    let mut picked_group = None;
    let mut picked_unread = false;
    let mut item = |ui: &mut Ui<'_>, label: &str, icon, action| {
        if ui.menu_item(label).icon(icon).clicked() {
            result = Some(action);
        }
    };
    if room.remote_id != 0 {
        item(ui, "复制 ID", IconName::Copy, Action::CopyId);
    }
    item(ui, "复制名称", IconName::Copy, Action::CopyName);
    ui.menu_separator();
    if context {
        item(
            ui,
            "在独立窗口打开",
            IconName::ExternalLink,
            Action::Detached,
        );
        item(ui, "搜索聊天记录", IconName::Search, Action::Search);
    }
    if room.group && topbar {
        ui.submenu("群工具").icon(IconName::Folder).children(|ui| {
            for (label, icon, action) in group_tools(crate::app::i18n::text(ui)) {
                if ui.menu_item(label).icon(icon).clicked() {
                    picked_group = Some(action);
                }
            }
            ui.menu_separator();
            if ui
                .menu_item(crate::app::i18n::text(ui).group_homework)
                .clicked()
            {
                picked_group = Some(Action::GroupHomework);
            }
            if ui
                .menu_item(crate::app::i18n::text(ui).group_lucky_word)
                .clicked()
            {
                picked_group = Some(Action::GroupLuckyWord);
            }
            if ui
                .menu_item(crate::app::i18n::text(ui).group_active_data)
                .clicked()
            {
                picked_group = Some(Action::GroupActiveData);
            }
            ui.submenu(crate::app::i18n::text(ui).group_member_manage)
                .children(|ui| {
                    if ui
                        .menu_item(crate::app::i18n::text(ui).group_member_manage_new)
                        .clicked()
                    {
                        picked_group = Some(Action::GroupMemberManageNew);
                    }
                    if ui
                        .menu_item(crate::app::i18n::text(ui).group_member_manage_old)
                        .clicked()
                    {
                        picked_group = Some(Action::GroupMemberManageOld);
                    }
                });
        });
    }
    let inline = inline_tools_mode(ui, inline_mode);
    if room.group && !context && !inline {
        for (label, icon, action) in group_tools(crate::app::i18n::text(ui)) {
            item(ui, label, icon, action);
        }
        ui.menu_separator();
    }
    item(ui, "高级检索与漫游", IconName::Search, Action::Tools);
    if !context || topbar {
        item(
            ui,
            "按 ID 查看合并转发",
            IconName::File,
            Action::ForwardById,
        );
    }
    item(ui, "会话相册", IconName::Image, Action::Gallery);
    item(
        ui,
        "文件传输与自动下载",
        IconName::Download,
        Action::Transfers,
    );
    if !context || topbar {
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
        // 未读状态会随新消息或已读回执实时变化，独立身份键避免影响后续菜单项的编号。
        let clicked = ui.key(
            ("room-menu-unread", room.account, room.id, room.remote_id),
            |ui| {
                ui.menu_item("定位首条未读")
                    .icon(IconName::ArrowUp)
                    .clicked()
            },
        );
        if clicked {
            picked_unread = true;
        }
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
    // 与 Electron 的「消息通知」一致：群聊四档，私聊协议只分两档。
    ui.submenu("消息通知").icon(IconName::Bell).children(|ui| {
        let modes = if room.group {
            NOTIFY_MODES.as_slice()
        } else {
            PRIVATE_NOTIFY_MODES.as_slice()
        };
        for (mode, label) in modes {
            if ui
                .menu_item(*label)
                .when(room.notify_mode == *mode, |item| item.icon(IconName::Check))
                .clicked()
            {
                picked_mode = Some(*mode);
            }
        }
    });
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
    item(ui, "忽略该会话", IconName::Ban, Action::Ignore);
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
        if room.account != 0 && room.remote_id != 0 {
            item(
                ui,
                "添加到 Noticer 白名单",
                IconName::Settings,
                Action::Noticer,
            );
        }
    }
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
    if let Some(mode) = picked_mode {
        result = Some(Action::NotifyMode(mode));
    }
    if picked_unread {
        result = Some(Action::UnreadPosition);
    }
    if let Some(action) = picked_group {
        result = Some(action);
    }
    result
}

pub fn apply(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, action: Action) -> bool {
    let result = execute(ui, chat, index, action);
    if let Err(error) = result {
        ui.toast(error).warning();
    }
    ui.request_repaint();
    result.is_ok()
}

fn execute(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    action: Action,
) -> Result<(), &'static str> {
    // 定位未读必须在选中/自动标为已读之前记录未读快照，否则 seek 会因计数清零而不创建。
    if matches!(action, Action::UnreadPosition) {
        lookup::unread(chat, index);
    }
    let room = chat.rooms.get(index).ok_or("会话已失效")?;
    let connected = chat.bridge.is_some();
    match action {
        Action::Open | Action::Search | Action::Gallery | Action::UnreadPosition => {
            if ui.window() == Window::MAIN {
                let mention_target = room.mention_target;
                chat.shell
                    .navigation
                    .visit(&chat.rooms[chat.selected], room);
                chat.shell.list_open = false;
                chat.select(index);
                if matches!(action, Action::Open)
                    && let Some(message) = mention_target
                {
                    chat.history.jump_to_message(chat.rooms[index].id, message);
                }
                if windows::detached(ui, chat) {
                    windows::open(ui, chat);
                }
            }
            match action {
                Action::Search => lookup::open(chat, index),
                Action::Gallery => gallery::open(chat, index),
                _ => {}
            }
        }
        Action::Tools => lookup::open_tools(ui, chat, index, lookup::Tab::Room),
        Action::ForwardById => crate::chat::forward::open_manual(ui, chat),
        Action::Transfers => transfers::open_manager(ui),
        Action::Noticer => crate::preferences::open_noticer(ui, chat, Some(index)),
        Action::Quick => {
            let key = crate::chat::shell::manage::room_key(&chat.groups, chat, room.account);
            chat.shell
                .navigation
                .toggle(ui, &chat.groups, &key, room.remote_id);
        }
        Action::Detached => {
            chat.fetch(index, false);
            windows::open_at(ui, chat, index);
        }
        Action::Details => directory::details(ui, chat, index),
        Action::Tab(tab) => directory::open_tab(ui, chat, index, tab),
        Action::GroupHomework
        | Action::GroupLuckyWord
        | Action::GroupActiveData
        | Action::GroupMemberManageNew
        | Action::GroupMemberManageOld => open_group_web(ui, room, action)?,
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
                crate::chat::history::launch_browser(&url).map_err(|_| "无法启动浏览器")?;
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
            // 会话级未读：与 clearRoomUnread 对称地走 updateRoom，重连后列表下发不会
            // 把这次标记冲掉。先派发再乐观写入，失败回执能把本地退回回执前的状态。
            let previous = (room.unread, room.manual_unread);
            let account = room.account;
            let remote = room.remote_id;
            if let Some(bridge) = chat.bridge.as_ref() {
                let request = chat
                    .shell
                    .navigation
                    .request(account, bridge.generation(account));
                chat.dispatch(index, |room_id| IcaCommand::SocketApiCallTracked {
                    request_id: request.request_id,
                    event: "updateRoom".into(),
                    args: vec![
                        serde_json::json!(room_id),
                        serde_json::json!({"unreadCount": 1, "at": false, "atMessageId": null}),
                    ],
                    expect_ack: false,
                })?;
                chat.rooms[index].unread_request = Some(request.request_id);
                chat.shell.navigation.await_reply(Pending {
                    request,
                    unread: Some((remote, previous.0, previous.1)),
                });
            }
            chat.rooms[index].manual_unread = true;
            chat.rooms[index].mirror.changed();
            chat.rooms[index].unread = previous.0.max(1);
        }

        Action::NotifyMode(mode) => {
            if !(1..=4).contains(&mode) {
                return Err("通知模式无效");
            }
            let priority = if mode != 1 {
                1
            } else if room.group {
                3
            } else {
                4
            };
            if room.notify_mode == mode {
                return Ok(());
            }
            if let Some(bridge) = chat.bridge.as_ref() {
                if !bridge.capabilities(room.account).notify_mode {
                    return match mode {
                        1 | 4 => execute(ui, chat, index, Action::Priority(priority)),
                        _ => Err("当前 Bridge 不支持此通知模式，请升级后重试"),
                    };
                }
                let request = chat
                    .shell
                    .navigation
                    .request(room.account, bridge.generation(room.account));
                chat.dispatch(index, |room_id| IcaCommand::SocketApiCallTracked {
                    request_id: request.request_id,
                    event: "setRoomNotifyMode".into(),
                    args: vec![serde_json::json!(room_id), serde_json::json!(mode)],
                    expect_ack: false,
                })?;
                chat.shell.navigation.await_reply(Pending {
                    request,
                    unread: None,
                });
                ui.toast("已请求更新消息通知模式");
            } else {
                // 离线演示没有回包：本机按同一映射落到优先级与免打扰。
                let room = &mut chat.rooms[index];
                room.notify_mode = mode;
                room.priority = priority;
                room.muted = mode != 1;
            }
        }
        Action::Ignore => ignore(ui, chat, index)?,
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
    // 只读历史库不能移除会话：连确认框都不弹，直接给可读拒绝。
    if chat.is_read_only() {
        ui.close_dialog("remove-chat");
        chat.shell.removing = None;
        ui.toast("只读历史库不能移除会话").warning();
        return;
    }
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
    chat.end_startup_selection();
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

/// 解析 getIgnoredChats 的回执。ACK 可能是名单本身，也可能再包一层数组；
/// 单条记录用 {id, name} 或缺省的 {roomId, roomName}，坏行跳过而不是整体失败。
pub fn ignored_chats(data: &serde_json::Value) -> Option<Vec<(i64, String)>> {
    let ack = data.get("ack")?.as_array()?;
    let rows = match ack.as_slice() {
        [only] if only.is_array() => only.as_array()?,
        _ => ack,
    };
    let mut list = Vec::with_capacity(rows.len());
    let mut valid = 0usize;
    for row in rows {
        let id = match row {
            serde_json::Value::Number(number) => number.as_i64(),
            other => other
                .get("id")
                .or_else(|| other.get("roomId"))
                .and_then(|id| id.as_i64().or_else(|| id.as_str()?.trim().parse().ok())),
        };
        let Some(id) = id else {
            continue;
        };
        valid += 1;
        let name = row
            .get("name")
            .or_else(|| row.get("roomName"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map_or_else(|| id.to_string(), str::to_owned);
        list.push((id, name));
    }
    // 合法空数组才代表权威空名单；非空但没有任何可识别条目视为畸形回包，
    // 不能拿它清空本机已有忽略记录。
    if !rows.is_empty() && valid == 0 {
        return None;
    }
    Some(list)
}

fn login_devices(data: &serde_json::Value) -> Option<Vec<crate::chat::shell::manage::LoginDevice>> {
    let ack = data.get("ack")?.as_array()?;
    let rows = match ack.as_slice() {
        [only] if only.is_array() => only.as_array()?,
        _ => ack,
    };
    let mut devices = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(object) = row.as_object() else {
            continue;
        };
        let Some(flag) = object
            .get("flag")
            .or_else(|| object.get("id"))
            .or_else(|| object.get("device"))
            .map(|value| {
                value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned)
            })
            .filter(|value| !value.trim().is_empty())
        else {
            continue;
        };
        let text = |keys: &[&str]| {
            keys.iter()
                .find_map(|key| object.get(*key).and_then(serde_json::Value::as_str))
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or_default()
                .to_owned()
        };
        devices.push(crate::chat::shell::manage::LoginDevice {
            flag,
            name: text(&["name", "deviceName", "nickname"]),
            platform: text(&["platform", "kind", "app"]),
            active: text(&["last_active", "lastActive", "lastTime", "time"]),
        });
    }
    Some(devices)
}

fn login_device_delete_reply(data: &serde_json::Value) -> (bool, Option<String>) {
    let Some(ack) = data.get("ack").and_then(first_object) else {
        return (true, None);
    };
    let ok = ack
        .get("ok")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let message = ack
        .get("error")
        .or_else(|| ack.get("message"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    (ok, message)
}

/// 回包换成权威名单；形状不认识时保留内存列表并留一次可读提示。
fn apply_ignored_chats(chat: &mut Chat, account: usize, payload: &serde_json::Value) {
    let data = payload.get(0).unwrap_or(payload);
    let Some(event) = data["event"].as_str() else {
        return;
    };
    // 设置类请求发出去了就不再回滚；真正的失败走带 kind=commandFailed 的分支。
    if matches!(event, "setRoomNotifyMode" | "updateRoom") {
        let generation = chat.bridge.as_ref().map_or(0, |b| b.generation(account));
        if let Some(pending) = chat.shell.navigation.take_reply(account, generation, data)
            && let Some((remote, _, _)) = pending.unread
            && let Some(room) = room_of(chat, account, remote)
            && room.unread_request == Some(pending.request.request_id)
        {
            room.unread_request = None;
        }
        return;
    }
    if event == "syncNotificationSettings" {
        apply_notification_sync(chat, account, data);
        return;
    }
    let generation = chat.bridge.as_ref().map_or(0, |b| b.generation(account));
    if event == "getLoginDevices" {
        if chat
            .shell
            .navigation
            .devices
            .matches(account, generation, data)
        {
            if let Some(devices) = login_devices(data) {
                chat.shell.navigation.devices.complete(devices);
            } else {
                chat.shell.navigation.devices.fail("设备列表回包无法解析");
            }
        }
        return;
    }
    if event == "deleteLoginDevice" {
        if chat
            .shell
            .navigation
            .devices
            .delete_matches(account, generation, data)
        {
            let (ok, message) = login_device_delete_reply(data);
            chat.shell.navigation.devices.complete_delete(ok, message);
        }
        return;
    }
    if event != "getIgnoredChats" {
        return;
    }
    let Some(request_id) = data["requestId"].as_u64() else {
        return;
    };
    if let Some(rows) = ignored_chats(data) {
        chat.shell
            .navigation
            .apply_ignored(account, request_id, rows);
    } else if chat.shell.navigation.finish_ignored(account, request_id) {
        chat.status = format!("账号 {account} · 忽略名单回包无法解析，已保留本地列表");
    }
}

/// 通知同步的回执：只认本账号且仍在等回执的那一次；过期代际或没有等待时忽略。
/// 失败不回滚服务端已广播的权威设置。
fn apply_notification_sync(chat: &mut Chat, account: usize, data: &serde_json::Value) {
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    // 只认本账号、本连接代际的等待；旧连接的迟到回执不会消费新连接的等待或改新配置。
    let Some(_) = chat.shell.navigation.take_sync(account, generation, data) else {
        return;
    };
    match sync_reply(data) {
        SyncReply::Done(synced) => {
            chat.status = format!("账号 {account} · 已同步 QQ 通知设置（更新 {synced} 个群聊）");
        }
        SyncReply::Failed(error) => {
            chat.status = format!(
                "账号 {account} · 同步 QQ 通知设置失败：{}，已保留当前设置",
                sync_reason(error.as_deref())
            );
        }
    }
}

/// Bridge 的同步结果：`{ ok, syncedGroups, error? }`，ACK 可能多包一层数组。
enum SyncReply {
    Done(usize),
    Failed(Option<String>),
}

fn first_object(value: &serde_json::Value) -> Option<&serde_json::Map<String, serde_json::Value>> {
    match value {
        serde_json::Value::Object(map) => Some(map),
        serde_json::Value::Array(list) => list.iter().find_map(first_object),
        _ => None,
    }
}

fn sync_reply(data: &serde_json::Value) -> SyncReply {
    let Some(object) = data.get("ack").and_then(first_object) else {
        return SyncReply::Failed(None);
    };
    let Some(ok) = object.get("ok").and_then(serde_json::Value::as_bool) else {
        return SyncReply::Failed(None);
    };
    if ok {
        let synced = object
            .get("syncedGroups")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize;
        SyncReply::Done(synced)
    } else {
        let error = object
            .get("error")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned);
        SyncReply::Failed(error)
    }
}

/// 只翻译原版适配器会给出的几类原因；未知原文不直接显示给用户。
fn sync_reason(error: Option<&str>) -> &'static str {
    match error {
        Some(text) if text.contains("不支持") => "当前协议适配器不支持同步 QQ 通知设置",
        Some(text) if text.contains("未登录") || text.contains("存储") => {
            "当前未登录或存储未就绪"
        }
        _ => "同步 QQ 通知设置失败，请稍后重试",
    }
}

fn report_failed_setting(chat: &mut Chat, account: usize, data: &serde_json::Value) {
    let generation = chat.bridge.as_ref().map_or(0, |b| b.generation(account));
    let Some(request) = chat.shell.navigation.take_reply(account, generation, data) else {
        return;
    };
    let hint = if request.unread.is_some() {
        request.rollback_unread(&mut chat.rooms);
        "未读状态未能同步，请核对当前未读"
    } else {
        "通知设置未能提交，已保留当前设置"
    };
    chat.status = format!("账号 {account} · {hint}");
}

fn room_of(chat: &mut Chat, account: usize, remote: i64) -> Option<&mut Room> {
    chat.rooms
        .iter_mut()
        .find(|room| room.account == account && room.remote_id == remote)
}

/// 只消费本账号、当前仍存在的会话命令，不向界面转发服务端原始错误信息。
pub fn event(chat: &mut Chat, account: usize, event: &crate::ica::BridgeEvent) {
    let payload = match &event.kind {
        crate::ica::BridgeEventKind::SocketApiResponse(payload) => {
            apply_ignored_chats(chat, account, payload);
            return;
        }
        crate::ica::BridgeEventKind::CommandFailed(payload) => payload,
        _ => return,
    };
    let data = payload.get(0).unwrap_or(payload);
    // socketApiCall 的失败回包没有 roomId：先按事件名收尾，再按账号找回待确认的操作。
    if data["kind"].as_str() == Some("socketApiCall")
        && let Some(event) = data["event"].as_str()
    {
        match event {
            "getIgnoredChats" => {
                if let Some(request_id) = data["requestId"].as_u64()
                    && chat.shell.navigation.finish_ignored(account, request_id)
                {
                    chat.status = format!("账号 {account} · 忽略名单同步失败，已保留本地列表");
                }
            }
            "getLoginDevices" => {
                let generation = chat.bridge.as_ref().map_or(0, |b| b.generation(account));
                if chat
                    .shell
                    .navigation
                    .devices
                    .request
                    .as_ref()
                    .is_some_and(|request| request.matches(account, generation, data))
                {
                    chat.shell
                        .navigation
                        .devices
                        .fail(data["message"].as_str().unwrap_or("读取设备列表失败"));
                }
            }
            "deleteLoginDevice" => {
                let generation = chat.bridge.as_ref().map_or(0, |b| b.generation(account));
                if chat
                    .shell
                    .navigation
                    .devices
                    .delete_matches(account, generation, data)
                {
                    chat.shell
                        .navigation
                        .devices
                        .complete_delete(false, data["message"].as_str().map(str::to_owned));
                }
            }
            "syncNotificationSettings" => {
                let reason = if data["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("超时"))
                {
                    "等待回执超时"
                } else {
                    "请求未能完成"
                };
                let generation = chat.bridge.as_ref().map_or(0, |b| b.generation(account));
                if chat
                    .shell
                    .navigation
                    .take_sync(account, generation, data)
                    .is_some()
                {
                    chat.status =
                        format!("账号 {account} · 同步 QQ 通知设置失败：{reason}，已保留当前设置");
                }
            }
            _ => report_failed_setting(chat, account, data),
        }
        return;
    }
    let Some(remote) = data["roomId"].as_i64() else {
        return;
    };
    // 批量清理的移除等待：失败回执只撤掉同账号同代际的记录，会话随即恢复显示。
    if data["kind"].as_str() == Some("removeChat") {
        let generation = chat
            .bridge
            .as_ref()
            .map_or(0, |bridge| bridge.generation(account));
        if let Some(removal) = chat
            .shell
            .navigation
            .take_removal(account, remote, generation)
        {
            chat.status = format!(
                "账号 {account} · {}：移除会话失败，已恢复显示",
                removal.name
            );
            return;
        }
    }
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
        Some("ignoreChat") => "忽略会话",
        Some("removeIgnoredChat") => "恢复忽略的会话",
        _ => return,
    };
    chat.status = format!(
        "账号 {account} · {}：{operation}失败，请重新同步后再试",
        room.name
    );
}
