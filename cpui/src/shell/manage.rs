//! 会话导航与账户内批量操作。保留稳定键，不保留可漂移的列表下标。

use crate::groups::Groups;
use crate::ica::IcaCommand;
use crate::model::{Chat, Room};
use crate::shell::{Action, actions};
use cpui::{IconName, Key, Shortcut, Ui};

/// 被忽略的会话。协议房间号与账号一起保存，恢复时只按这两项匹配。
#[derive(Clone, PartialEq, Eq)]
pub struct Ignored {
    pub account: usize,
    pub remote: i64,
    pub name: String,
}

/// 批量清理的时间范围：只处理最后活跃时间早于该天数的会话。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Age {
    Any,
    Days(u32),
}

impl Age {
    fn matches(self, room: &Room, now: i64) -> bool {
        match self {
            Self::Any => true,
            // 没有活跃时间的会话不参与按时间清理，避免误隐藏刚从列表拿到的空会话。
            Self::Days(days) => {
                room.activity_ms > 0
                    && now.saturating_sub(room.activity_ms) >= i64::from(days) * 86_400_000
            }
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Any => "未置顶的已读会话".into(),
            Self::Days(days) => format!("{days} 天无新消息"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    account: usize,
    local: i64,
    remote: i64,
}
impl Target {
    fn of(room: &Room) -> Self {
        Self {
            account: room.account,
            local: room.id,
            remote: room.remote_id,
        }
    }
    fn index(self, chat: &Chat) -> Option<usize> {
        if self.account != chat.room().account {
            return None;
        }
        chat.rooms
            .iter()
            .position(|r| !r.hidden && Self::of(r) == self)
    }
}

fn room_index(chat: &Chat, account: usize, remote: i64) -> Option<usize> {
    chat.rooms
        .iter()
        .position(|r| r.account == account && r.remote_id == remote && !r.hidden)
}

/// 已发出、等回执的会话设置。Bridge 的失败回包只有 kind/event、没有 roomId，
/// 只能按（账号，事件名）找回是哪一次操作，失败时把本地状态退回快照。
#[derive(Clone, Copy)]
pub enum Pending {
    Notify {
        account: usize,
        remote: i64,
        previous: (u8, u8, bool),
    },
    Unread {
        account: usize,
        remote: i64,
        previous: (usize, bool),
    },
}

impl Pending {
    pub fn account(self) -> usize {
        match self {
            Self::Notify { account, .. } | Self::Unread { account, .. } => account,
        }
    }
    pub fn event(self) -> &'static str {
        match self {
            Self::Notify { .. } => "setRoomNotifyMode",
            Self::Unread { .. } => "updateRoom",
        }
    }
}

#[derive(Default)]
pub struct Navigation {
    back: Vec<Target>,
    forward: Vec<Target>,
    /// 快捷会话只记（账号键, 协议房间号）。账号键是分组文件键（Bridge 地址 + 登录身份），
    /// 用账号序号会在配置增删账号后指到别人的会话。
    shortcuts: Vec<(String, i64)>,
    loaded: bool,
    /// 忽略名单：Bridge 才是权威来源，内存里的只是最近一次同步或本次忽略的结果。
    pub ignored: Vec<Ignored>,
    /// 已向 Bridge 要过忽略名单的账号：失败也记下，避免每帧重发。
    pub ignored_synced: Vec<usize>,
    /// 正在等忽略名单回包的账号。
    pub ignored_pending: Vec<usize>,
    /// 已发出、等回执的会话设置；只保留最近的若干条，断线后不会无限增长。
    pub pending: Vec<Pending>,
    batch: Option<Batch>,
}

impl Navigation {
    pub fn visit(&mut self, from: &Room, to: &Room) {
        if from.id == to.id || from.account != to.account {
            return;
        }
        if self.back.len() >= 64 {
            self.back.remove(0);
        }
        self.back.push(Target::of(from));
        self.forward.clear();
    }

    /// 本机保存的快捷会话在第一次用到时读入，之后一直跟随内存里的顺序。
    pub fn ensure_loaded(&mut self, groups: &Groups) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.shortcuts = groups.shortcuts();
    }

    /// 测试入口：直接给出一份快捷会话，跳过本机文件。
    #[cfg(test)]
    pub fn load_shortcuts(&mut self, shortcuts: Vec<(String, i64)>) {
        self.loaded = true;
        self.shortcuts = shortcuts;
    }

    /// 快捷项只在同一账号键的会话上命中；列表下标与账号序号都不参与。
    pub fn quick(&self, key: &str, remote: i64) -> bool {
        self.shortcuts
            .iter()
            .any(|(owner, room)| owner == key && *room == remote)
    }

    /// 切换快捷会话：先写盘成功再更新内存，避免界面显示的是一份没落盘的状态。
    /// 离线演示没有账号键（无服务与登录身份），只在本次运行里保留。
    pub fn toggle(&mut self, ui: &mut Ui<'_>, groups: &Groups, key: &str, remote: i64) {
        self.ensure_loaded(groups);
        let entry = (key.to_owned(), remote);
        let mut next = self.shortcuts.clone();
        let removed = self.quick(key, remote);
        if removed {
            next.retain(|item| *item != entry);
        } else {
            let count = next.iter().filter(|(owner, _)| owner == key).count();
            if count >= 9 {
                ui.toast("每个账号最多设置 9 个快捷会话").warning();
                return;
            }
            next.push(entry);
        }
        if !persisted(key) {
            self.shortcuts = next;
            ui.toast(if removed {
                "已移出快捷会话"
            } else {
                "离线演示：快捷会话只在本次运行保留"
            });
            return;
        }
        match groups.save_shortcuts(&next) {
            Ok(()) => {
                self.shortcuts = next;
                ui.toast(if removed {
                    "已移出快捷会话"
                } else {
                    "已保存快捷会话"
                });
            }
            // 写失败保留旧列表，界面上不会出现一份没落盘的状态。
            Err(error) => {
                ui.toast(error).warning();
            }
        }
    }

    /// 记下一次等回执的会话设置。
    pub fn await_reply(&mut self, request: Pending) {
        if self.pending.len() >= 32 {
            self.pending.remove(0);
        }
        self.pending.push(request);
    }

    /// 回包到达（发出成功或失败）时取走最早一条同账号同事件的记录。
    pub fn take_reply(&mut self, account: usize, event: &str) -> Option<Pending> {
        let index = self
            .pending
            .iter()
            .position(|request| request.account() == account && request.event() == event)?;
        Some(self.pending.remove(index))
    }

    /// 用 Bridge 回包替换某个账号的忽略名单；回包前本地忽略的条目在账号列表里一并保留。
    pub fn apply_ignored(&mut self, account: usize, rows: Vec<(i64, String)>) {
        self.ignored.retain(|entry| entry.account != account);
        for (remote, name) in rows {
            self.ignore(account, remote, name);
        }
        self.finish_ignored(account);
    }

    /// 回包失败或缺字段：保留现有名单，只记下已经问过，等用户手动重新同步。
    pub fn finish_ignored(&mut self, account: usize) {
        self.ignored_pending.retain(|owner| *owner != account);
        if !self.ignored_synced.contains(&account) {
            self.ignored_synced.push(account);
        }
    }

    pub fn ignore(&mut self, account: usize, remote: i64, name: String) {
        if self
            .ignored
            .iter()
            .any(|entry| entry.account == account && entry.remote == remote)
        {
            return;
        }
        self.ignored.push(Ignored {
            account,
            remote,
            name,
        });
    }

    pub fn unignore(&mut self, account: usize, remote: i64) {
        self.ignored
            .retain(|entry| entry.account != account || entry.remote != remote);
    }
}

fn travel(ui: &mut Ui<'_>, chat: &mut Chat, back: bool) {
    let nav = &chat.shell.navigation;
    let history = if back { &nav.back } else { &nav.forward };
    let Some((pos, index)) = history.iter().enumerate().rev().find_map(|(pos, key)| {
        key.index(chat)
            .filter(|i| *i != chat.selected)
            .map(|i| (pos, i))
    }) else {
        ui.toast("没有可切换的访问记录");
        return;
    };
    let old = Target::of(chat.room());
    let nav = &mut chat.shell.navigation;
    if back {
        nav.back.remove(pos);
        nav.forward.push(old);
    } else {
        nav.forward.remove(pos);
        nav.back.push(old);
    }
    chat.shell.reveal = true;
    chat.shell.list_open = false;
    chat.select(index);
    if crate::windows::detached(ui, chat) {
        crate::windows::open(ui, chat);
    }
}

/// 离线演示没有服务与登录身份，用固定键；演示只有一个账号，不会串到别人。
pub const OFFLINE_KEY: &str = "offline";

/// 账号键：分组文件键（Bridge 地址 + 登录身份）优先，其次登录号，最后是离线演示。
/// 账号序号是配置数组的下标，配置一改就指向别人，绝不进键。
pub fn room_key(groups: &Groups, chat: &Chat, account: usize) -> String {
    if let Some(key) = groups.local_key(account) {
        return key;
    }
    if chat.bridge.is_none() {
        return OFFLINE_KEY.to_owned();
    }
    chat.account_uid(account)
        .map_or_else(|| OFFLINE_KEY.to_owned(), |uin| format!("uin-{uin}"))
}

/// 只有绑定过分组文件的账号才落盘：分组键是服务地址 + 登录身份的摘要。
/// 回退键（离线 / 仅登录号）缺服务信息，写进文件会在换 Bridge 后指到别的账号。
fn persisted(key: &str) -> bool {
    key != OFFLINE_KEY && !key.starts_with("uin-")
}

fn quick_targets<'a>(chat: &'a Chat, groups: &'a Groups) -> impl Iterator<Item = usize> + 'a {
    let account = chat.room().account;
    let key = room_key(groups, chat, account);
    chat.shell
        .navigation
        .shortcuts
        .iter()
        .filter(move |(owner, _)| *owner == key)
        .filter_map(move |(_, remote)| room_index(chat, account, *remote))
}

pub fn shortcuts(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    let back = ui.shortcut_pressed(Shortcut::new(Key::Left).alt());
    let forward = ui.shortcut_pressed(Shortcut::new(Key::Right).alt());
    if back || forward {
        ui.take_key(if back { Key::Left } else { Key::Right });
        travel(ui, chat, back);
        return true;
    }
    let Some(n) = ('1'..='9').position(|key| ui.shortcut_pressed(Shortcut::new(key).alt())) else {
        return false;
    };
    chat.shell.navigation.ensure_loaded(&chat.groups);
    let target = quick_targets(chat, &chat.groups).nth(n);
    if let Some(i) = target {
        chat.shell.reveal = true;
        actions::apply(ui, chat, i, Action::Open);
    }
    true
}

#[derive(Clone, Copy)]
enum Operation {
    Read,
    Hide,
    Restore,
}
struct Batch {
    operation: Operation,
    age: Age,
    rooms: Vec<(Target, i64, usize)>,
}

fn eligible(room: &Room, operation: Operation, age: Age, now: i64) -> bool {
    match operation {
        Operation::Read => room.unread > 0,
        Operation::Hide => {
            !room.pinned
                && !room.hidden
                && room.unread == 0
                && room.draft.is_empty()
                && room.reply.is_none()
                && age.matches(room, now)
        }
        Operation::Restore => room.hidden,
    }
}

pub fn button(ui: &mut Ui<'_>, chat: &mut Chat, socket: &mut crate::socket::SocketUi) {
    let account = chat.room().account;
    chat.shell.navigation.ensure_loaded(&chat.groups);
    let trigger = ui
        .button("会话管理")
        .icon(IconName::More)
        .ghost()
        .icon_only()
        .tooltip("会话管理与快捷导航")
        .response();
    let mut batch = None;
    let mut target = None;
    let mut restore = None;
    ui.dropdown_menu(&trigger).children(|ui| {
        // 打开会话管理时按需向 Bridge 要一次权威忽略名单：被忽略的会话本来就不在 setAllRooms
        // 里，只有这样才能在重启后把名单列出来恢复。回包前不重复发送。
        let ask = chat.bridge.is_some()
            && !chat.shell.navigation.ignored_synced.contains(&account)
            && !chat.shell.navigation.ignored_pending.contains(&account);
        if ask {
            chat.shell.navigation.ignored_pending.push(account);
            let request = chat.dispatch_account(
                account,
                IcaCommand::SocketApiCall {
                    event: "getIgnoredChats".into(),
                    args: Vec::new(),
                    expect_ack: true,
                },
            );
            if let Err(error) = request {
                chat.shell.navigation.finish_ignored(account);
                ui.toast(error).warning();
            }
        }
        ui.menu_label("当前账号");
        if ui
            .menu_item(crate::i18n::text(ui).account_resources)
            .icon(IconName::Inbox)
            .clicked()
        {
            crate::resources::open(chat);
        }
        if ui.menu_item("全群自动签到").icon(IconName::Timer).clicked() {
            crate::auto_sign::open(chat);
        }
        if ui
            .menu_item("Socket.IO 状态")
            .icon(IconName::Info)
            .clicked()
        {
            socket.open();
        }
        let now = chrono::Utc::now().timestamp_millis();
        for (action, age, label, icon) in [
            (Operation::Read, Age::Any, "全部已读", IconName::Check),
            (
                Operation::Hide,
                Age::Any,
                "隐藏未置顶的已读会话",
                IconName::EyeOff,
            ),
            (
                Operation::Hide,
                Age::Days(7),
                "清理 7 天无新消息的会话",
                IconName::Timer,
            ),
            (
                Operation::Hide,
                Age::Days(30),
                "清理 30 天无新消息的会话",
                IconName::Timer,
            ),
            (
                Operation::Restore,
                Age::Any,
                "恢复所有隐藏会话",
                IconName::Eye,
            ),
        ] {
            let matches = |r: &Room| r.account == account && eligible(r, action, age, now);
            if ui
                .menu_item(label)
                .icon(icon)
                .disabled(!chat.rooms.iter().any(matches))
                .clicked()
            {
                let rooms = chat
                    .rooms
                    .iter()
                    .filter(|r| matches(r))
                    .map(|room| (Target::of(room), room.activity_ms, room.unread))
                    .collect();
                batch = Some(Batch {
                    operation: action,
                    age,
                    rooms,
                });
            }
        }
        ui.menu_separator();
        if ui
            .menu_item("后退")
            .icon(IconName::ArrowLeft)
            .shortcut(Shortcut::new(Key::Left).alt())
            .disabled(
                !chat
                    .shell
                    .navigation
                    .back
                    .iter()
                    .any(|key| key.index(chat).is_some_and(|i| i != chat.selected)),
            )
            .clicked()
        {
            travel(ui, chat, true);
        }
        if ui
            .menu_item("前进")
            .icon(IconName::ArrowRight)
            .shortcut(Shortcut::new(Key::Right).alt())
            .disabled(
                !chat
                    .shell
                    .navigation
                    .forward
                    .iter()
                    .any(|key| key.index(chat).is_some_and(|i| i != chat.selected)),
            )
            .clicked()
        {
            travel(ui, chat, false);
        }
        if quick_targets(chat, &chat.groups).next().is_some() {
            ui.menu_label("快捷会话");
            for (digit, index) in ('1'..='9').zip(quick_targets(chat, &chat.groups)) {
                if ui
                    .menu_item(&chat.rooms[index].name)
                    .shortcut(Shortcut::new(digit).alt())
                    .clicked()
                {
                    target = Some(index);
                }
            }
        }
        let ignored: Vec<Ignored> = chat
            .shell
            .navigation
            .ignored
            .iter()
            .filter(|entry| entry.account == account)
            .cloned()
            .collect();
        if !ignored.is_empty() {
            ui.menu_separator();
            ui.menu_label(format_args!("已忽略的会话 · {}", ignored.len()));
            for entry in ignored {
                if ui
                    .menu_item(format_args!("恢复 {}", entry.name))
                    .icon(IconName::Eye)
                    .clicked()
                {
                    restore = Some((entry.account, entry.remote));
                }
            }
        }
    });
    if let Some(index) = target {
        actions::apply(ui, chat, index, Action::Open);
    }
    if let Some((owner, remote)) = restore
        && let Err(error) = actions::unignore(ui, chat, owner, remote)
    {
        ui.toast(error).warning();
    }
    if let Some(batch) = batch {
        chat.shell.navigation.batch = Some(batch);
        ui.open_dialog("chat-batch");
    }
}

pub fn confirm(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(batch) = chat.shell.navigation.batch.as_ref() else {
        return;
    };
    let range = batch.age.label();
    let (title, explain) = match batch.operation {
        Operation::Read => (
            "全部已读".to_owned(),
            "当前账号所有未读会话（含隐藏会话）将标为已读。连接时同步到 Bridge。".to_owned(),
        ),
        Operation::Hide => (
            format!("批量隐藏 · {range}"),
            format!("仅本次运行隐藏当前账号{range}、已读且无草稿的会话，可随时恢复。"),
        ),
        Operation::Restore => (
            "恢复隐藏会话".to_owned(),
            "恢复当前账号下所有隐藏会话。".to_owned(),
        ),
    };
    let confirmed = ui
        .alert_dialog(
            "chat-batch",
            format_args!("{title} · {} 个会话", batch.rooms.len()),
        )
        .description(&explain)
        .cancel("取消")
        .confirm("确认")
        .confirmed();
    if !confirmed {
        if !ui.is_dialog_open("chat-batch") {
            chat.shell.navigation.batch = None;
        }
        return;
    }
    let batch = chat.shell.navigation.batch.take().unwrap();
    let mut skipped = batch.rooms.len();
    let account = chat.room().account;
    let now = chrono::Utc::now().timestamp_millis();
    // 确认期间如果有新消息或切换身份，不对变化后的会话执行原请求。
    let targets: std::collections::HashMap<_, _> = batch
        .rooms
        .into_iter()
        .map(|(key, stamp, count)| (key.local, (key, stamp, count)))
        .collect();
    for i in 0..chat.rooms.len() {
        let room = &chat.rooms[i];
        if room.account != account
            || !eligible(room, batch.operation, batch.age, now)
            || targets.get(&room.id) != Some(&(Target::of(room), room.activity_ms, room.unread))
        {
            continue;
        }
        match batch.operation {
            Operation::Read => {
                if actions::mark_read(chat, i).is_err() {
                    continue;
                }
            }
            Operation::Hide => chat.rooms[i].hidden = true,
            Operation::Restore => chat.rooms[i].hidden = false,
        }
        skipped -= 1;
    }
    if skipped > 0 {
        ui.toast(format_args!("{skipped} 个会话已变化或不可用，请重新检查"))
            .warning();
    }
    ui.request_repaint();
}
