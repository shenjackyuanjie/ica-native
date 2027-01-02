//! 会话导航与账户内批量操作。保留稳定键，不保留可漂移的列表下标。

use crate::features::resources::{self, Tool};
use std::time::{Duration, Instant};

use crate::chat::groups::Groups;
use crate::chat::lookup;
use crate::chat::shell::{Action, actions, demo_guide};
use crate::ica::IcaCommand;
use crate::model::{Chat, Room};
use cpui::{IconName, Key, Shortcut, Ui};

/// Bridge 的 removeChat 没有逐条 ACK：超时仍未在会话快照里确认就恢复显示。
pub const REMOVAL_TIMEOUT: Duration = Duration::from_secs(15);
/// 同步通知设置允许 Bridge 拉取 QQ 群掩码后再回执；超时只清除等待。
pub const SYNC_TIMEOUT: Duration = Duration::from_secs(40);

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
    Hours(u32),
    Days(u32),
}

impl Age {
    fn matches(self, room: &Room, now: i64) -> bool {
        match self {
            Self::Any => true,
            // 没有活跃时间的会话不参与按时间清理，避免误隐藏刚从列表拿到的空会话。
            Self::Hours(hours) => {
                room.activity_ms > 0
                    && now.saturating_sub(room.activity_ms) >= i64::from(hours) * 3_600_000
            }
            Self::Days(days) => {
                room.activity_ms > 0
                    && now.saturating_sub(room.activity_ms) >= i64::from(days) * 86_400_000
            }
        }
    }

    pub fn label(self, tr: &crate::app::i18n::Text) -> String {
        match self {
            Self::Any => tr.shell_cleanup_all_unpinned.to_owned(),
            Self::Hours(hours) => {
                format!("{hours} {} {}", tr.shell_hours, tr.shell_no_new_messages)
            }
            Self::Days(days) => format!("{days} {} {}", tr.shell_days, tr.shell_no_new_messages),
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

/// 单项设置仅在乐观标未读时保存旧未读数；通知模式始终等待服务端广播。
pub struct Pending {
    pub request: Sync,
    pub unread: Option<(i64, usize, bool)>,
}

impl Pending {
    pub fn rollback_unread(&self, rooms: &mut [Room]) {
        if let Some((remote, count, manual)) = self.unread
            && let Some(room) = rooms.iter_mut().find(|r| {
                r.account == self.request.account
                    && r.remote_id == remote
                    && r.unread_request == Some(self.request.request_id)
            })
        {
            room.unread_request = None;
            if room.manual_unread && room.unread == count.max(1) {
                room.manual_unread = manual;
                room.unread = count;
                room.mirror.changed();
            }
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
    /// 本连接代际已尝试同步忽略名单的账号：成功或失败都记下，避免逐帧重发；
    /// 断线重置时清理，重连后的新代际可重新获取权威名单。
    pub ignored_synced: Vec<(usize, u64)>,
    /// 正在等忽略名单回包的原请求。
    pub ignored_pending: Vec<IgnoredPending>,
    ignored_seq: u64,
    /// 已发出、等回执的会话设置；只保留最近的若干条，断线后不会无限增长。
    pub pending: Vec<Pending>,
    /// 已发出 removeChat、尚未在 Bridge 会话快照里确认移除的会话。
    pub removals: Vec<Removal>,
    /// 正在等待 Bridge 回执的 QQ 通知设置同步。
    pub syncing: Vec<Sync>,
    /// 已登录设备面板及其请求状态。
    pub devices: DeviceManager,
    sequence: u64,
    batch: Option<Batch>,
}

/// 乐观清理的会话：只从可见列表里摘掉，不改 Room 本身。
/// 失败、超时或连接换代后撤掉记录即可原样恢复。
pub struct Removal {
    pub account: usize,
    pub local: i64,
    pub remote: i64,
    pub name: String,
    pub generation: u64,
    pub started: Instant,
}

/// 一次忽略名单请求的关联信息：回执必须同时匹配账号与唯一请求号，
/// 旧连接迟到的成功/失败回执不能结算新连接发出的请求。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IgnoredPending {
    pub account: usize,
    pub generation: u64,
    pub request_id: u64,
}

/// 请求号只在本机用于关联 Socket.IO 成功和失败回执。
pub struct Sync {
    pub account: usize,
    pub generation: u64,
    pub started: Instant,
    pub request_id: u64,
}

impl Sync {
    pub fn matches(&self, account: usize, generation: u64, data: &serde_json::Value) -> bool {
        self.account == account
            && self.generation == generation
            && data["requestId"].as_u64() == Some(self.request_id)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoginDevice {
    pub flag: String,
    pub name: String,
    pub platform: String,
    pub active: String,
}

#[derive(Default)]
pub struct DeviceManager {
    pub open: bool,
    pub account: usize,
    pub request: Option<Sync>,
    pub devices: Option<Vec<LoginDevice>>,
    pub error: Option<String>,
    pub confirm: Option<usize>,
    pub deleting: Option<(String, Sync)>,
}

impl DeviceManager {
    pub fn begin(&mut self, account: usize, request: Sync) {
        self.open = true;
        self.account = account;
        self.request = Some(request);
        self.devices = None;
        self.error = None;
        self.confirm = None;
        self.deleting = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.request = None;
        self.deleting = None;
        self.confirm = None;
    }

    pub fn matches(&self, account: usize, generation: u64, data: &serde_json::Value) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.matches(account, generation, data))
    }

    pub fn complete(&mut self, devices: Vec<LoginDevice>) {
        self.request = None;
        self.devices = Some(devices);
        self.error = None;
    }

    pub fn fail(&mut self, message: impl Into<String>) {
        self.request = None;
        self.error = Some(message.into());
    }

    pub fn begin_delete(&mut self, flag: String, request: Sync) {
        self.confirm = None;
        self.deleting = Some((flag, request));
    }

    pub fn delete_matches(
        &self,
        account: usize,
        generation: u64,
        data: &serde_json::Value,
    ) -> bool {
        self.deleting
            .as_ref()
            .is_some_and(|(_, request)| request.matches(account, generation, data))
    }

    pub fn complete_delete(&mut self, ok: bool, message: Option<String>) -> Option<String> {
        let (flag, _) = self.deleting.take()?;
        if ok {
            if let Some(devices) = &mut self.devices {
                devices.retain(|device| device.flag != flag);
            }
            self.error = None;
        } else {
            self.error = Some(message.unwrap_or_else(|| "移除设备失败".into()));
        }
        Some(flag)
    }
}

impl Navigation {
    pub fn request(&mut self, account: usize, generation: u64) -> Sync {
        self.sequence = self.sequence.wrapping_add(1);
        Sync {
            account,
            generation,
            started: Instant::now(),
            request_id: self.sequence,
        }
    }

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

    pub fn take_reply(
        &mut self,
        account: usize,
        generation: u64,
        data: &serde_json::Value,
    ) -> Option<Pending> {
        let index = self.pending.iter().position(|p| {
            p.request.matches(account, generation, data)
                && data["event"]
                    == if p.unread.is_some() {
                        "updateRoom"
                    } else {
                        "setRoomNotifyMode"
                    }
        })?;
        Some(self.pending.remove(index))
    }

    /// 本代际是否已请求或已尝试过忽略名单，供菜单单飞判断。
    pub fn ignored_attempted(&self, account: usize, generation: u64) -> bool {
        self.ignored_synced
            .iter()
            .any(|&(owner, expected)| owner == account && expected == generation)
            || self
                .ignored_pending
                .iter()
                .any(|entry| entry.account == account && entry.generation == generation)
    }

    /// 发起忽略名单请求并返回唯一关联号；本地派发失败也调用此函数。
    pub fn start_ignored(&mut self, account: usize, generation: u64) -> u64 {
        self.ignored_seq = self.ignored_seq.wrapping_add(1);
        let request_id = self.ignored_seq;
        self.ignored_pending.push(IgnoredPending {
            account,
            generation,
            request_id,
        });
        request_id
    }

    /// 断线或账号重置：清掉该账号的忽略名单在途/已尝试标记，让新连接重新取证。
    pub fn reset_account(&mut self, account: usize) {
        self.ignored_pending
            .retain(|entry| entry.account != account);
        self.ignored_synced.retain(|&(owner, _)| owner != account);
    }

    /// 用 Bridge 回包替换某个账号的忽略名单；关联号不属于当前在途请求的迟到回包直接忽略。
    pub fn apply_ignored(
        &mut self,
        account: usize,
        request_id: u64,
        rows: Vec<(i64, String)>,
    ) -> bool {
        let Some(pos) = self
            .ignored_pending
            .iter()
            .position(|entry| entry.account == account && entry.request_id == request_id)
        else {
            return false;
        };
        let pending = self.ignored_pending.remove(pos);
        self.ignored.retain(|entry| entry.account != account);
        for (remote, name) in rows {
            self.ignore(account, remote, name);
        }
        self.mark_ignored_synced(account, pending.generation);
        true
    }

    /// 异步失败、畸形回包或本地派发失败：结算当前在途代际并记为本代际已尝试；
    /// 保留现有名单，避免菜单每帧重发，断线重连后仍可重新请求。
    pub fn finish_ignored(&mut self, account: usize, request_id: u64) -> bool {
        let Some(pos) = self
            .ignored_pending
            .iter()
            .position(|entry| entry.account == account && entry.request_id == request_id)
        else {
            return false;
        };
        let pending = self.ignored_pending.remove(pos);
        self.mark_ignored_synced(account, pending.generation);
        true
    }

    fn mark_ignored_synced(&mut self, account: usize, generation: u64) {
        if !self
            .ignored_synced
            .iter()
            .any(|&(owner, expected)| owner == account && expected == generation)
        {
            self.ignored_synced.push((account, generation));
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

    /// 该会话是否正在等待 Bridge 确认移除；只认账号、本地行键与协议房间号都相同的一项。
    pub fn removing(&self, room: &Room) -> bool {
        self.removals.iter().any(|entry| {
            entry.account == room.account
                && entry.local == room.id
                && entry.remote == room.remote_id
        })
    }

    /// 当前账号是否已有一次同步在等回执；同账号不重复发送。
    pub fn is_syncing(&self, account: usize) -> bool {
        self.syncing.iter().any(|entry| entry.account == account)
    }

    /// 取走同账号、同连接代际的同步等待；迟到、旧代际或别的账号的回执不会命中。
    pub fn take_sync(
        &mut self,
        account: usize,
        generation: u64,
        data: &serde_json::Value,
    ) -> Option<Sync> {
        let index = self
            .syncing
            .iter()
            .position(|entry| entry.matches(account, generation, data))?;
        Some(self.syncing.remove(index))
    }

    /// 取走同账号、同协议房间、同连接代际的移除等待。
    pub fn take_removal(
        &mut self,
        account: usize,
        remote: i64,
        generation: u64,
    ) -> Option<Removal> {
        let index = self.removals.iter().position(|entry| {
            entry.account == account && entry.remote == remote && entry.generation == generation
        })?;
        Some(self.removals.remove(index))
    }
}

/// 最近一个移除或同步超时的剩余等待时间；界面据此安排定时重绘，
/// 没有键盘/鼠标输入时也能按时结算补偿。
pub fn next_wake(chat: &Chat) -> Option<Duration> {
    let navigation = &chat.shell.navigation;
    let now = Instant::now();
    let removals = navigation
        .removals
        .iter()
        .map(|entry| (entry.started + REMOVAL_TIMEOUT).saturating_duration_since(now));
    let syncs = navigation
        .syncing
        .iter()
        .map(|entry| (entry.started + SYNC_TIMEOUT).saturating_duration_since(now));
    let pending = navigation
        .pending
        .iter()
        .map(|p| (p.request.started + SYNC_TIMEOUT).saturating_duration_since(now));
    removals.chain(syncs).chain(pending).min()
}

/// 每帧收尾：已从会话列表消失的清理视为 Bridge 已确认；换连接、账号或超时的清理恢复显示，
/// 未回执的同步只清理等待。只影响记录里的账号与代际。
pub fn reconcile(chat: &mut Chat) {
    reconcile_at(chat, Instant::now());
}

pub fn reconcile_at(chat: &mut Chat, now: Instant) {
    let Chat {
        rooms,
        shell,
        bridge,
        status,
        ..
    } = chat;
    let navigation = &mut shell.navigation;
    let generation = |account: usize| bridge.as_ref().map_or(0, |b| b.generation(account));
    let mut notices: Vec<String> = Vec::new();
    navigation.removals.retain(|entry| {
        let exists = rooms.iter().any(|room| {
            room.account == entry.account
                && room.id == entry.local
                && room.remote_id == entry.remote
        });
        if !exists {
            return false;
        }
        if bridge.is_none() || generation(entry.account) != entry.generation {
            notices.push(format!(
                "账号 {} · {}：连接已更新，移除会话未确认，已恢复显示",
                entry.account, entry.name
            ));
            return false;
        }
        if now.saturating_duration_since(entry.started) >= REMOVAL_TIMEOUT {
            notices.push(format!(
                "账号 {} · {}：移除会话超时未确认，已恢复显示",
                entry.account, entry.name
            ));
            return false;
        }
        true
    });
    navigation.pending.retain(|p| {
        let keep = generation(p.request.account) == p.request.generation
            && now.saturating_duration_since(p.request.started) < SYNC_TIMEOUT;
        if !keep && p.unread.is_some() {
            p.rollback_unread(rooms);
            notices.push(format!(
                "账号 {} · 未读状态未能同步，请核对当前未读",
                p.request.account
            ));
        }
        keep
    });
    navigation.syncing.retain(|entry| {
        // 新连接或离线后的配置属于新代际，旧连接的等待作废。
        if bridge.is_none() || generation(entry.account) != entry.generation {
            notices.push(format!(
                "账号 {} · 连接已更新，已忽略未完成的 QQ 通知同步，当前设置不变",
                entry.account
            ));
            return false;
        }
        if now.saturating_duration_since(entry.started) < SYNC_TIMEOUT {
            return true;
        }
        notices.push(format!(
            "账号 {} · 同步 QQ 通知设置超时，已保留当前设置",
            entry.account
        ));
        false
    });
    if let Some(notice) = notices.pop() {
        *status = notice;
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
    if crate::app::windows::detached(ui, chat) {
        crate::app::windows::open(ui, chat);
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
    if chat.is_demo() {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Read,
    /// 对齐 Electron 的清理会话：通过 removeChat 永久移出会话列表，不是本地隐藏。
    Cleanup,
    Restore,
}
struct Batch {
    operation: Operation,
    age: Age,
    rooms: Vec<(Target, i64, usize)>,
}

fn preset_age(behavior: crate::preferences::ClearRoomsBehavior) -> Option<Age> {
    match behavior {
        crate::preferences::ClearRoomsBehavior::Disabled => None,
        crate::preferences::ClearRoomsBehavior::Hour => Some(Age::Hours(1)),
        crate::preferences::ClearRoomsBehavior::Day => Some(Age::Days(1)),
        crate::preferences::ClearRoomsBehavior::Week => Some(Age::Days(7)),
        crate::preferences::ClearRoomsBehavior::AllUnpined => Some(Age::Any),
    }
}

fn eligible(room: &Room, operation: Operation, age: Age, now: i64) -> bool {
    match operation {
        Operation::Read => room.unread > 0,
        // 与原版清理一致：按置顶策略时清理全部未置顶会话，按时间时清理超过范围的；
        // 只保护本地手动隐藏与正在等待移除确认的会话。
        Operation::Cleanup => !room.pinned && !room.hidden && age.matches(room, now),
        Operation::Restore => room.hidden,
    }
}

#[derive(Default)]
pub struct MenuOutcome {
    batch: Option<Batch>,
    target: Option<usize>,
    restore: Option<(usize, i64)>,
    sync: bool,
    preferences: bool,
    noticer: bool,
    image_cache: bool,
    about: bool,
    resource: Option<Tool>,
}

/// 会话管理按钮与顶栏「选项」共用的下拉菜单；偏好与演示导览只放在顶栏版本。
pub fn dropdown(
    ui: &mut Ui<'_>,
    trigger: &cpui::Response,
    chat: &mut Chat,
    socket: &mut crate::app::socket::SocketUi,
    include_preferences: bool,
) {
    let outcome = ui
        .dropdown_menu(trigger)
        .children(|ui| section(ui, chat, socket, include_preferences))
        .unwrap_or_default();
    apply_outcome(ui, chat, outcome);
}

/// 只绘制管理菜单内容并返回待结算动作，供顶栏的紧凑合并菜单复用。
pub fn section(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    socket: &mut crate::app::socket::SocketUi,
    include_preferences: bool,
) -> MenuOutcome {
    chat.shell.navigation.ensure_loaded(&chat.groups);
    menu_content(ui, chat, socket, include_preferences)
}

fn menu_content(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    socket: &mut crate::app::socket::SocketUi,
    include_preferences: bool,
) -> MenuOutcome {
    let account = chat.rooms.get(chat.selected).map_or(0, |room| room.account);
    let mut outcome = MenuOutcome::default();
    if include_preferences {
        if ui
            .menu_item(crate::app::i18n::text(ui).preferences_title)
            .icon(IconName::Settings)
            .shortcut(Shortcut::command(','))
            .clicked()
        {
            outcome.preferences = true;
        }
        if chat.bridge.is_some()
            && ui
                .menu_item("Noticer 设置")
                .icon(IconName::Settings)
                .clicked()
        {
            outcome.noticer = true;
        }
        if ui
            .menu_item(crate::app::i18n::text(ui).cache_overview_menu)
            .icon(IconName::Image)
            .clicked()
        {
            outcome.image_cache = true;
        }
        if ui
            .menu_item(crate::app::i18n::text(ui).preferences_page_about)
            .icon(IconName::Info)
            .clicked()
        {
            outcome.about = true;
        }
        for tool in Tool::ALL {
            if ui.menu_item(tool.title(ui)).icon(tool.icon()).clicked() {
                outcome.resource = Some(tool);
            }
        }
        outcome.target = demo_guide::pick(ui, chat);
        ui.menu_separator();
    }
    // 打开会话管理时按需向 Bridge 要一次权威忽略名单：被忽略的会话本来就不在 setAllRooms
    // 里，只有这样才能在重启后把名单列出来恢复。回包前不重复发送。
    let connected = chat.bridge.is_some() && chat.account_uid(account).is_some();
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    let ask = connected && !chat.shell.navigation.ignored_attempted(account, generation);
    if ask {
        let request_id = chat.shell.navigation.start_ignored(account, generation);
        let request = chat.dispatch_account(
            account,
            IcaCommand::SocketApiCallTracked {
                event: "getIgnoredChats".into(),
                args: Vec::new(),
                expect_ack: true,
                request_id,
            },
        );
        if let Err(error) = request {
            // 本地派发失败也记为本代际已尝试，避免菜单持续打开时逐帧重发；
            // 断线重连进入新代际后仍会重新获取。
            chat.shell.navigation.finish_ignored(account, request_id);
            ui.toast(error).warning();
        }
    }
    ui.menu_label("当前账号");
    if ui
        .menu_item(crate::app::i18n::text(ui).shell_global_search)
        .icon(IconName::Search)
        .shortcut(Shortcut::command('f').shift())
        .disabled(chat.selected >= chat.rooms.len())
        .clicked()
    {
        lookup::open_tools(ui, chat, chat.selected, lookup::Tab::Global);
    }
    if ui.menu_item("全群自动签到").icon(IconName::Timer).clicked() {
        crate::features::auto_sign::view::open(ui, chat);
    }
    if ui.menu_item("QQ 关系网").clicked() {
        crate::features::relation::open(ui, chat);
    }
    // 与原版设置页的「同步 QQ 通知设置」同一个 Bridge 事件；离线演示没有可同步的账号。
    let busy = chat.shell.navigation.is_syncing(account);
    if ui
        .menu_item(if busy {
            "正在同步 QQ 通知设置…"
        } else {
            "同步 QQ 通知设置"
        })
        .icon(IconName::Sync)
        .disabled(!connected || busy || !actions::can_sync(chat, account))
        .clicked()
    {
        outcome.sync = true;
    }
    if ui
        .menu_item("Socket.IO 状态")
        .icon(IconName::Info)
        .clicked()
    {
        socket.open();
    }
    let now = chrono::Utc::now().timestamp_millis();
    if let Some(age) = preset_age(chat.preferences.reading().clear_rooms_behavior) {
        let matches = |r: &Room| {
            r.account == account
                && eligible(r, Operation::Cleanup, age, now)
                && !chat.shell.navigation.removing(r)
        };
        let allowed = !chat.is_read_only();
        if ui
            .menu_item(format!(
                "{}（{}）",
                crate::app::i18n::text(ui).shell_cleanup_button,
                age.label(crate::app::i18n::text(ui))
            ))
            .icon(IconName::Trash)
            .disabled(!allowed || !chat.rooms.iter().any(matches))
            .clicked()
        {
            let rooms = chat
                .rooms
                .iter()
                .filter(|r| matches(r))
                .map(|room| (Target::of(room), room.activity_ms, room.unread))
                .collect();
            outcome.batch = Some(Batch {
                operation: Operation::Cleanup,
                age,
                rooms,
            });
        }
    }
    for (action, age, label, icon) in [
        (Operation::Read, Age::Any, "全部已读", IconName::Check),
        (
            Operation::Cleanup,
            Age::Any,
            "清理所有未置顶会话",
            IconName::Trash,
        ),
        (
            Operation::Cleanup,
            Age::Days(7),
            "清理 7 天无新消息的会话",
            IconName::Timer,
        ),
        (
            Operation::Cleanup,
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
        let matches = |r: &Room| {
            r.account == account
                && eligible(r, action, age, now)
                && !chat.shell.navigation.removing(r)
        };
        // 只读历史库不允许清理会话：菜单项直接禁用，点不到。
        let allowed = action != Operation::Cleanup || !chat.is_read_only();
        if ui
            .menu_item(label)
            .icon(icon)
            .disabled(!allowed || !chat.rooms.iter().any(matches))
            .clicked()
        {
            let rooms = chat
                .rooms
                .iter()
                .filter(|r| matches(r))
                .map(|room| (Target::of(room), room.activity_ms, room.unread))
                .collect();
            outcome.batch = Some(Batch {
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
                outcome.target = Some(index);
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
                outcome.restore = Some((entry.account, entry.remote));
            }
        }
    }
    outcome
}

pub fn apply_outcome(ui: &mut Ui<'_>, chat: &mut Chat, outcome: MenuOutcome) {
    let account = chat.rooms.get(chat.selected).map_or(0, |room| room.account);
    if outcome.preferences {
        crate::preferences::open(ui);
    }
    if outcome.noticer {
        crate::preferences::open_noticer(ui, chat, None);
    }
    if outcome.image_cache {
        crate::preferences::cache_overview::open(ui);
    }
    if outcome.about {
        crate::preferences::open_about(ui, chat);
    }
    if let Some(tool) = outcome.resource {
        resources::open(ui, chat, tool);
    }
    if let Some(index) = outcome.target {
        actions::apply(ui, chat, index, Action::Open);
    }
    if let Some((owner, remote)) = outcome.restore
        && let Err(error) = actions::unignore(ui, chat, owner, remote)
    {
        ui.toast(error).warning();
    }
    if outcome.sync
        && let Err(error) = actions::sync_notifications(ui, chat, account)
    {
        ui.toast(error).warning();
    }
    if let Some(batch) = outcome.batch {
        chat.shell.navigation.batch = Some(batch);
        ui.open_dialog("chat-batch");
    }
}

pub fn button(ui: &mut Ui<'_>, chat: &mut Chat, socket: &mut crate::app::socket::SocketUi) {
    let trigger = ui
        .button("会话管理")
        .icon(IconName::More)
        .ghost()
        .icon_only()
        .tooltip("会话管理与快捷导航")
        .response();
    dropdown(ui, &trigger, chat, socket, false);
}

pub fn confirm(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(batch) = chat.shell.navigation.batch.as_ref() else {
        return;
    };
    let range = batch.age.label(crate::app::i18n::text(ui));
    let connected = chat.bridge.is_some();
    let (title, explain) = match batch.operation {
        Operation::Read => (
            "全部已读".to_owned(),
            "当前账号所有未读会话（含隐藏会话）将标为已读。连接时同步到 Bridge。".to_owned(),
        ),
        Operation::Cleanup => (
            format!("清理会话 · {range}"),
            if connected {
                format!(
                    "将从当前账号的 Bridge 会话列表永久移除{range}的会话（含未读与未发送草稿），不会退群或删除好友。"
                )
            } else if chat.is_demo() {
                format!("将从本次演示永久移除{range}的会话及其消息，不会退群或删除好友。")
            } else {
                "只读历史库不能移除会话。".to_owned()
            },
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
    let total = batch.rooms.len();
    let account = chat.room().account;
    let now = chrono::Utc::now().timestamp_millis();
    // 确认期间如果有新消息或切换身份，不对变化后的会话执行原请求。
    let targets: std::collections::HashMap<_, _> = batch
        .rooms
        .into_iter()
        .map(|(key, stamp, count)| (key.local, (key, stamp, count)))
        .collect();
    let chosen: Vec<usize> = (0..chat.rooms.len())
        .filter(|&i| {
            let room = &chat.rooms[i];
            room.account == account
                && eligible(room, batch.operation, batch.age, now)
                && !chat.shell.navigation.removing(room)
                && targets.get(&room.id) == Some(&(Target::of(room), room.activity_ms, room.unread))
        })
        .collect();
    let mut done = 0usize;
    match batch.operation {
        Operation::Read => {
            for &i in &chosen {
                if actions::mark_read(chat, i).is_ok() {
                    done += 1;
                }
            }
        }
        Operation::Cleanup if !connected && !chat.is_demo() => {
            // 只读历史库：菜单已禁用，这里再兜底一次，绝不改动内存里的真实历史。
            ui.toast("只读历史库不能清理会话").warning();
            return;
        }
        Operation::Cleanup if connected => {
            // removeChat 没有逐条 ACK：先乐观摘出可见列表，等回执失败时撤销记录即可恢复。
            let generation = chat.bridge.as_ref().map_or(0, |b| b.generation(account));
            for &i in &chosen {
                let room = &chat.rooms[i];
                let (local, remote, name) = (room.id, room.remote_id, room.name.clone());
                match chat.dispatch(i, IcaCommand::RemoveChat) {
                    Ok(()) => {
                        chat.shell.navigation.removals.push(Removal {
                            account,
                            local,
                            remote,
                            name,
                            generation,
                            started: Instant::now(),
                        });
                        done += 1;
                    }
                    Err(error) => {
                        ui.toast(error).warning();
                    }
                }
            }
            if done > 0 {
                ui.toast(format_args!("已请求清理 {done} 个会话，等待 Bridge 确认"));
            }
        }
        Operation::Cleanup => {
            chat.end_startup_selection();
            let ids: std::collections::HashSet<i64> =
                chosen.iter().map(|&i| chat.rooms[i].id).collect();
            let active = chat.room().id;
            chat.rooms
                .retain(|room| !(room.account == account && ids.contains(&room.id)));
            done = ids.len();
            if !chat.rooms.is_empty() && !chat.rooms.iter().any(|room| room.id == active) {
                chat.selected = chat
                    .rooms
                    .iter()
                    .position(|room| room.account == account && !room.hidden)
                    .unwrap_or(0);
                chat.focus_composer = false;
                ui.clear_focus();
            } else if let Some(position) = chat.rooms.iter().position(|room| room.id == active) {
                chat.selected = position;
            }
        }
        Operation::Restore => {
            for &i in &chosen {
                chat.rooms[i].hidden = false;
                done += 1;
            }
        }
    }
    let skipped = total.saturating_sub(done);
    if skipped > 0 {
        ui.toast(format_args!("{skipped} 个会话已变化或不可用，请重新检查"))
            .warning();
    }
    ui.request_repaint();
}
