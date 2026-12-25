//! 通讯录与群资料。查询结果属于账号和协议房间，不属于当前选中的列表下标。
mod avatar;
mod board;
mod common_groups;
mod contacts;
mod demo;
pub mod essence;
pub mod events;
pub mod export;
pub mod files;
mod group_info;
pub mod honor;
mod images;
pub mod manage;
mod member;
mod panel;
mod remark;
#[cfg(test)]
mod tests;
use crate::{
    ica::{BridgeEvent, IcaCommand},
    model::{Chat, Room},
};
pub use essence::set_essence;
pub use group_info::{ensure as ensure_group_info, subtitle as room_subtitle};
pub use member::GroupMember;
pub use panel::{GroupTab, details, open, open_tab, profile, show};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    ops::Deref,
};

/// 挂在 [`Chat`] 上的目录缓存：联系人按账号分区，群成员、公告板、群文件状态按 [`Key`] 分区，
/// 资料面板另按原生窗口保存打开时的账号与房间快照。缓存与列表下标无关，重排不会串群；
/// 回包先按账号和协议房间找回同一个会话，再结算对应请求。
#[derive(Default)]
pub struct Directory {
    contacts: HashMap<usize, contacts::Book>,
    groups: HashMap<Key, Roster>,
    boards: HashMap<Key, board::Board>,
    remarks: HashMap<Key, remark::State>,
    group_info: group_info::GroupInfo,
    pub extras: GroupExtras,
    next: u64,
    revision: u64,
    panels: HashMap<cpui::Window, panel::Panel>,
}
impl Directory {
    /// 在账号断开或注销时清理其联系人、群成员、公告板、群资料缓存、扩展资源及其资料面板，并推进修订号。
    ///
    /// 只清理本地缓存与窗口归属，不撤销远端数据或停止其它账号的任务；其它账号的列表项和窗口保持可用。
    pub fn reset(&mut self, account: usize) {
        self.contacts.remove(&account);
        self.groups.retain(|key, _| key.account != account);
        self.boards.retain(|key, _| key.account != account);
        self.remarks.retain(|key, _| key.account != account);
        self.group_info.reset(account);
        self.extras.reset(account);
        self.panels.retain(|_, p| p.account != account);
        self.revision = self.revision.wrapping_add(1);
    }
    fn request(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
    /// 群成员缓存修订号。成员加载、回执、失败与账号重置都会递增，
    /// 供关系网等读取方按需重建而不必每帧扫描全部成员。
    pub fn revision(&self) -> u64 {
        self.revision
    }
    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

/// 单个群的成员缓存状态。空成员列表也可能是有效已加载结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RosterState {
    /// 尚未请求，或没有对应群会话。
    Missing,
    /// 请求在途，等待回执或超时事件。
    Loading,
    /// 已成功收到响应，可读取 rows（可能为空）。
    Loaded,
    /// 最近一次请求失败，需要显式重试。
    Failed,
}

/// 供其他模块读取的群成员缓存视图；不暴露可变 Roster 或发送请求的入口。
#[derive(Clone, Copy)]
pub struct RosterView<'a> {
    pub rows: &'a [Member],
    pub state: RosterState,
    pub error: Option<&'static str>,
}

/// 按群缓存且由独立管理命令填充的附加资料：群文件、精华、荣誉、成员资料卡，以及等待交互结果的槽位。
/// 这些内容不属于消息模型，查询、上传、保存等由各自流程发起。账号重置只清掉该账号的文件/精华/荣誉、
/// 资料卡缓存及归属它的精华刷新槽位；其它待办槽位不在这里一并撤销。
#[derive(Default)]
pub struct GroupExtras {
    pub files: HashMap<Key, files::GroupFilesState>,
    pub essence: HashMap<Key, essence::EssenceState>,
    pub honor: HashMap<Key, honor::HonorState>,
    pub profiles: HashMap<(usize, i64), Value>,
    pub pending_upload: Option<Key>,
    pub pending_export_members: Option<Key>,
    pub pending_export_contacts: Option<(usize, bool)>,
    pub pending_essence_refresh: Option<Key>,
}

impl GroupExtras {
    pub fn reset(&mut self, account: usize) {
        self.files.retain(|k, _| k.account != account);
        self.essence.retain(|k, _| k.account != account);
        self.honor.retain(|k, _| k.account != account);
        self.profiles.retain(|(acc, _), _| *acc != account);
        if self
            .pending_essence_refresh
            .is_some_and(|k| k.account == account)
        {
            self.pending_essence_refresh = None;
        }
    }
}

/// 群级缓存或窗口的归属键：账号下标、协议房间号和 CPUI 稳定本地房间 ID。
/// 单独的群号不足以区分重新登录后的新本地会话，因此跨事件结算和面板关闭都先核对整个键。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub account: usize,
    pub remote: i64,
    pub local: i64,
}
impl Key {
    /// 尚未建立聊天会话的通讯录群。只用于只读成员名单，不可交给会话写操作。
    fn directory_group(account: usize, remote: i64) -> Self {
        Self {
            account,
            remote,
            local: 0,
        }
    }
    /// 从当前房间模型拍下归属快照；之后用它查缓存，不随所选下标或列表重排变化。
    pub fn of(room: &Room) -> Self {
        Self {
            account: room.account,
            remote: room.remote_id,
            local: room.id,
        }
    }
    /// 在当前房间列表中重新定位完整归属键；房间已关闭或列表中已无三项全部匹配的会话时返回 `None`。
    pub fn index(self, chat: &Chat) -> Option<usize> {
        chat.rooms.iter().position(|room| Self::of(room) == self)
    }
}

/// 头像地址：群使用群号，好友使用 QQ 号。
pub fn avatar_url(remote_id: i64, group: bool) -> String {
    let abs = remote_id.unsigned_abs();
    if group {
        format!("https://p.qlogo.cn/gh/{abs}/{abs}/0/")
    } else {
        format!("https://q1.qlogo.cn/g?b=qq&nk={abs}&s=0")
    }
}

/// 群文件接口用正数群号，会话里保存的是负数协议房间号。
pub fn group_gin(remote: i64) -> Option<i64> {
    remote.checked_abs().filter(|&n| remote < 0 && n > 0)
}
/// 与原客户端共用身份、名片匹配、禁言和权限规则。
pub struct Member {
    pub id: i64,
    raw: GroupMember,
}
impl Deref for Member {
    type Target = GroupMember;
    fn deref(&self) -> &Self::Target {
        &self.raw
    }
}
impl Member {
    pub fn name(&self) -> &str {
        self.display_name().trim()
    }
    fn parse(value: &Value) -> Option<Self> {
        let mut v = value.clone();
        let id = v.get("user_id").or_else(|| v.get("uin"))?;
        let id = id.as_i64().or_else(|| id.as_str()?.trim().parse().ok())?;
        if id <= 1 {
            return None;
        }
        v["user_id"] = id.into();
        let mut raw: GroupMember = serde_json::from_value(v).ok()?;
        if raw.display_name().trim().is_empty() {
            raw.nickname = id.to_string();
        }
        Some(Self { id, raw })
    }
}

#[derive(Default)]
struct Roster {
    rows: Vec<Member>,
    loading: bool,
    error: Option<&'static str>,
    ban: Option<(i64, u64)>,
    note: Option<&'static str>,
}
impl Roster {
    fn state(&self) -> RosterState {
        if self.loading {
            RosterState::Loading
        } else if self.error.is_some() {
            RosterState::Failed
        } else {
            RosterState::Loaded
        }
    }
    fn find(&self, id: i64) -> Option<&Member> {
        self.rows.iter().find(|m| m.id == id)
    }
    fn apply(&mut self, values: &Value) {
        self.loading = false;
        let mut seen = HashSet::new();
        let Some(list) = values.as_array() else {
            self.error = Some("成员响应格式无效，请刷新");
            return;
        };
        let mut rows: Vec<_> = list
            .iter()
            .filter_map(Member::parse)
            .filter(|m| seen.insert(m.id))
            .collect();
        if rows.is_empty() && !list.is_empty() {
            self.error = Some("无法解析成员，请刷新");
            return;
        }
        rows.sort_by_cached_key(|m| {
            (
                std::cmp::Reverse(m.role_rank()),
                m.name().to_lowercase(),
                m.id,
            )
        });
        self.rows = rows;
        self.error = None;
        self.note = None;
    }
    fn demo(room: &Room) -> Self {
        let mut seen = HashSet::new();
        let mut entries = vec![];
        for m in &room.messages {
            if m.system || m.author.is_empty() || m.sender_id <= 1 || !seen.insert(m.sender_id) {
                continue;
            }
            let mut entry = json!({"user_id":m.sender_id,"nickname":m.author,"role":if m.mine {"owner"} else {"member"}});
            if room.id == demo::WALK_ROOM
                && room.remote_id == demo::WALK_ROOM
                && m.sender_id == 10002
            {
                entry["role"] = json!("admin");
                entry["card"] = json!("林栀 · 摄影");
                entry["remark"] = json!("明信片搭档");
                entry["title"] = json!("取景向导");
                entry["level"] = json!("3");
            }
            entries.push(entry);
        }
        let mut result = Self::default();
        result.apply(&Value::Array(entries));
        result
    }
}

fn roster(chat: &Chat, index: usize) -> Option<&Roster> {
    let room = chat.rooms.get(index)?;
    roster_at(chat, Key::of(room))
}
fn roster_at(chat: &Chat, key: Key) -> Option<&Roster> {
    chat.directory.groups.get(&key).or_else(|| {
        chat.directory
            .groups
            .get(&Key::directory_group(key.account, key.remote))
    })
}

/// 共同群查询和关系网共用每账号的成员请求名额，包括尚未打开的群。
pub const MEMBER_LOAD_CONCURRENCY: usize = 12;
pub fn member_load_slots(chat: &Chat, account: usize) -> usize {
    let in_flight = chat
        .directory
        .groups
        .iter()
        .filter(|(key, roster)| key.account == account && (roster.loading || roster.ban.is_some()))
        .count();
    MEMBER_LOAD_CONCURRENCY.saturating_sub(in_flight)
}
/// 只读返回该下标当前群已缓存的成员，不触发加载；未请求或无对应群会话时为空，刷新失败时仍可能保留旧行。
/// 空切片无法区分未请求、失败无缓存与有效空名单，需要状态时使用 [`roster_view`]。
pub fn members(chat: &Chat, index: usize) -> &[Member] {
    roster(chat, index).map_or(&[], |r| r.rows.as_slice())
}
pub fn loading(chat: &Chat, index: usize) -> bool {
    roster(chat, index).is_some_and(|r| r.loading)
}
/// 按缓存键读取群成员状态与成员行；不会触发请求。
pub fn roster_view(chat: &Chat, key: Key) -> RosterView<'_> {
    match roster_at(chat, key) {
        Some(roster) => RosterView {
            rows: &roster.rows,
            state: roster.state(),
            error: roster.error,
        },
        None => RosterView {
            rows: &[],
            state: RosterState::Missing,
            error: None,
        },
    }
}

/// 返回当前账号与目标成员的群权限等级；成员名单未成功加载时不提供管理入口。
pub fn moderation_roles(chat: &Chat, index: usize, target: i64) -> Option<(u8, u8)> {
    let room = chat.rooms.get(index)?;
    if !room.group {
        return None;
    }
    let uid = chat.account_uid(room.account)?;
    let view = roster_view(chat, Key::of(room));
    if view.state != RosterState::Loaded {
        return None;
    }
    let actor = view.rows.iter().find(|member| member.id == uid)?;
    let target = view.rows.iter().find(|member| member.id == target)?;
    Some((actor.role_rank(), target.role_rank()))
}
pub fn set_self_card(chat: &mut Chat, index: usize, card: String) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let Some(uid) = chat.account_uid(room.account) else {
        return;
    };
    let key = Key::of(room);
    if let Some(r) = chat.directory.groups.get_mut(&key)
        && let Some(m) = r.rows.iter_mut().find(|m| m.id == uid)
    {
        m.raw.card = card;
    }
}

/// getGroupMembers 没有请求号。按群单飞，等待 Bridge 的 ACK 或超时事件，失败仅手动重试。
pub fn load_members(chat: &mut Chat, index: usize, refresh: bool) -> Result<(), String> {
    let room = chat
        .rooms
        .get(index)
        .filter(|r| r.group)
        .ok_or("仅群聊可加载成员")?;
    let key = Key::of(room);
    let detached = Key::directory_group(key.account, key.remote);
    if let Some(roster) = chat.directory.groups.remove(&detached) {
        chat.directory.groups.entry(key).or_insert(roster);
    }
    if let Some(r) = chat.directory.groups.get(&key)
        && (!refresh || r.loading || r.ban.is_some())
    {
        return r.error.map_or(Ok(()), |e| Err(e.into()));
    }
    if chat.is_demo() {
        let mut roster = Roster::demo(room);
        if let Some(uid) = chat.account_uid(key.account)
            && let Some(edited) = chat
                .directory
                .groups
                .get(&key)
                .and_then(|old| old.find(uid))
            && let Some(member) = roster.rows.iter_mut().find(|m| m.id == uid)
        {
            member.raw.card.clone_from(&edited.card);
        }
        chat.directory.groups.insert(key, roster);
        chat.directory.changed();
        return Ok(());
    }
    fetch_members(chat, key, Some(index))
}

fn fetch_members(chat: &mut Chat, key: Key, index: Option<usize>) -> Result<(), String> {
    if group_gin(key.remote).is_none() {
        return Err("群号无效".into());
    }
    let command = IcaCommand::FetchGroupMembers {
        room_id: key.remote,
    };
    let result = match index {
        Some(index) => chat.dispatch(index, |_| command),
        None => chat.dispatch_account(key.account, command),
    };
    chat.directory.changed();
    let r = chat.directory.groups.entry(key).or_default();
    r.loading = result.is_ok();
    r.error = result.err();
    result.map_err(String::from)
}

/// 关系网等批量行情使用：只在未请求或显式允许重试失败项时派发，
/// 复用 load_members 的单飞、错误记录与响应处理。
pub fn retry_members(chat: &mut Chat, index: usize, retry_failed: bool) -> Result<bool, String> {
    let Some(room) = chat.rooms.get(index).filter(|r| r.group) else {
        return Err("仅群聊可加载成员".into());
    };
    let state = roster_view(chat, Key::of(room)).state;
    match state {
        RosterState::Missing => {
            load_members(chat, index, false)?;
            Ok(true)
        }
        RosterState::Failed if retry_failed => {
            load_members(chat, index, true)?;
            Ok(true)
        }
        RosterState::Loading | RosterState::Loaded | RosterState::Failed => Ok(false),
    }
}

/// 结算已认证账号的目录与管理回包；事件只在这里分发到缓存，不发送新命令。
///
/// 联系人分页、群资料、文件管理分别按请求号或归属键更新；其余群事件要求负协议房间号能对到该账号
/// 的现有群，或者共同群查询正在读取的尚未建立会话的通讯录群。成员名单只接受在途请求，
/// 禁言成功只认匹配的目标与时长；无法定位账号群的载荷忽略，
/// 不能用当前选中项代替来源房间。失败回执只写对应群的提示，不在无匹配群时凭空创建目录缓存。
pub fn event(chat: &mut Chat, account: usize, event: &BridgeEvent) {
    let name = event.name();
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    if matches!(name, "contactsPartResponse" | "contactsPartFailed") {
        if remark::contacts_response(chat, account, name, data) {
            return;
        }
        let request_id = data["requestId"].as_u64();
        let groups = chat
            .directory
            .contacts
            .get_mut(&account)
            .and_then(|book| book.receive(data, name == "contactsPartFailed"));
        if let (Some(rows), Some(request_id)) = (groups, request_id) {
            chat.directory
                .group_info
                .apply_at(account, request_id, rows);
        }
        return;
    }
    if matches!(name, "groupInfoResponse" | "groupInfoFailed") {
        chat.directory.group_info.receive(account, name, data);
        return;
    }
    if matches!(
        name,
        "fileManagerResponse" | "groupFileUploadCompleted" | "socketApiResponse"
    ) || (name == "commandFailed"
        && matches!(
            data["kind"].as_str(),
            Some("uploadGroupFile" | "fileManagerCall" | "socketApiCall")
        ))
    {
        events::on_event(chat, account, name, data);
        if name != "commandFailed" {
            return;
        }
    }
    if !matches!(
        name,
        "groupMembersResponse"
            | "groupBanRequested"
            | "groupAdmin"
            | "commandFailed"
            | "groupAnnouncementsResponse"
            | "groupAnnouncementsFailed"
            | "groupAnnouncementActionDone"
            | "groupAnnouncementActionFailed"
    ) {
        return;
    }
    let Some(remote) = data["roomId"]
        .as_i64()
        .or_else(|| data["groupId"].as_i64().map(|id| -id))
        .filter(|n| *n < 0)
    else {
        return;
    };
    let detached = Key::directory_group(account, remote);
    let detached_response = (name == "groupMembersResponse"
        || (name == "commandFailed" && data["kind"] == "fetchGroupMembers"))
        && chat
            .directory
            .groups
            .get(&detached)
            .is_some_and(|r| r.loading);
    let key = if detached_response {
        detached
    } else {
        let Some(room) = chat
            .rooms
            .iter()
            .find(|r| r.account == account && r.remote_id == remote && r.group)
        else {
            return;
        };
        Key::of(room)
    };
    if name.starts_with("groupAnnouncement") {
        board::receive(chat, key, name, data);
        return;
    }
    let Some(r) = chat.directory.groups.get_mut(&key) else {
        return;
    };
    match name {
        "groupMembersResponse" if r.loading => {
            r.apply(&data["members"]);
            chat.directory.changed();
        }
        "groupBanRequested"
            if r.ban.is_some()
                && r.ban == data["targetId"].as_i64().zip(data["duration"].as_u64()) =>
        {
            r.ban = None;
            r.loading = true;
            r.note = Some("管理请求已提交，正在刷新成员列表");
        }
        "groupAdmin" => {
            r.note = Some("群管理员状态已变化，请刷新成员列表");
        }
        "commandFailed" => match data["kind"].as_str() {
            Some("fetchGroupMembers") if r.loading => {
                r.loading = false;
                r.error = Some("成员加载失败，请刷新");
                chat.directory.changed();
            }
            Some("setGroupBan" | "setGroupAdmin" | "setGroupKick" | "setGroupLeave") => {
                r.ban = None;
                r.note = Some("群管理请求失败，请核对权限");
            }
            Some("sendGroupSign" | "sendGroupPoke") => {
                r.note = Some("群操作未成功，请检查连接与权限");
            }
            _ => {}
        },
        _ => {}
    }
}
