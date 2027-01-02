//! 会话、全局和发言人检索共用查询快照。编辑表单不影响在途请求或下一页。

use std::collections::HashSet;

use super::hit::{DateRange, Hit, matches_keyword};
use super::page::{Page, Pending};
use super::sender::{SenderScope, resolve_sender_id};
use crate::bridge::messages::Redactions;
use crate::chat::lookup::{Lookup, Tab};
use crate::model::{Chat, Message, Room};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum RoomFilter {
    #[default]
    All,
    Private,
    Group,
}

impl RoomFilter {
    pub fn accepts(self, group: bool) -> bool {
        match self {
            Self::All => true,
            Self::Private => !group,
            Self::Group => group,
        }
    }
}

/// 检索标签页上可编辑的原始输入；它们只是下一次查询的草稿，不修改已经冻结的 [`Query`]。
#[derive(Default)]
pub struct Form {
    pub keyword: String,
    pub start: String,
    pub end: String,
    pub room_filter: RoomFilter,
}

/// 一个检索标签（当前会话、全局或发送者）的界面状态：表单、已展示结果与最多一个在途请求。
///
/// `query` 保存当前结果对应的冻结条件、翻页游标与去重/遮蔽索引；`form` 可以继续被编辑，
/// 直到用户再次提交才替换它。`waiting` 仅表示网络请求在途，离线本地检索与演示数据不以它计时。
/// `more` 只说明服务端还可能有下一页，`stopped` 记录用户是否中止当前请求；错误不会清空旧结果。
#[derive(Default)]
pub struct Archive {
    pub form: Form,
    pub results: Vec<Hit>,
    pub more: bool,
    pub stopped: bool,
    pub error: Option<String>,
    pub waiting: Option<Pending>,
    // 未使用检索的会话不分配三份分页、去重和遮蔽索引。
    pub query: Option<Box<Query>>,
}

/// 一次已提交检索的冻结快照，供本地扫描和后续所有服务端分页共用。
///
/// `room=None` 表示账号级跨会话查询，否则固定到发起时的协议房间号；`snapshot` 是首次检索时间，
/// 老桥按发送者分页时用它保持窗口稳定。`seen` 在收到原始页后去重，`redacted` 记住检索中
/// 已发现的遮蔽，二者都不能让被隐藏的结果因翻页或晚到响应重新出现。
pub struct Query {
    pub account: usize,
    pub generation: u64,
    pub room: Option<i64>,
    pub room_filter: RoomFilter,
    pub keyword: String,
    pub needle: String,
    pub dates: DateRange,
    pub sender_id: Option<i64>,
    pub name: String,
    pub snapshot: i64,
    pub page: Page,
    pub seen: HashSet<(i64, String)>,
    pub redacted: Redactions,
}

impl Query {
    fn new(chat: &Chat, index: usize, tab: Tab, form: &Form) -> Result<Self, &'static str> {
        let host = &chat.rooms[index];
        let account = host.account;
        let filter = &host.lookup.sender_filter;
        let dates = DateRange::parse(&form.start, &form.end)?;
        let keyword = form.keyword.trim().to_owned();
        let (sender_id, name) = if tab == Tab::Sender {
            let sender = resolve_sender_id(chat, account, filter);
            if sender.0.is_none() && sender.1.is_empty() {
                return Err("请输入发送者 QQ 号或昵称");
            }
            sender
        } else {
            if keyword.is_empty() && dates.is_unbounded() {
                return Err("请输入关键词或选择起止日期");
            }
            (None, String::new())
        };
        let all =
            tab == Tab::Global || (tab == Tab::Sender && filter.scope == SenderScope::AllRooms);
        Ok(Self {
            account,
            generation: chat.bridge.as_ref().map_or(0, |b| b.generation(account)),
            room: (!all).then_some(host.remote_id),
            room_filter: if all {
                form.room_filter
            } else {
                RoomFilter::All
            },
            needle: keyword.to_lowercase(),
            keyword,
            dates,
            sender_id,
            name,
            snapshot: chrono::Local::now().timestamp_millis(),
            page: Page::default(),
            seen: HashSet::new(),
            redacted: Redactions::default(),
        })
    }

    /// 判断协议消息是否已被本查询确认遮蔽，或已被所属账号的实时遮蔽表隐藏；不修改任何状态。
    pub fn blocked(&self, chat: &Chat, remote: i64, id: &str) -> bool {
        self.redacted.reason(remote, id).is_some()
            || chat
                .bridge
                .as_ref()
                .and_then(|b| b.redactions(self.account))
                .is_some_and(|redactions| redactions.reason(remote, id).is_some())
    }

    /// 将指定房间的一条内存消息按冻结条件投影为命中；调用方负责先按账号和查询范围筛选要扫描的房间。
    ///
    /// 系统、隐藏占位及带任何遮蔽标记的消息都排除，再检查日期、正文/附件关键词和发送者范围。
    /// 只有通过上述内容与发送者过滤、且未被本查询或账号遮蔽表拦截的有远端 ID 消息才登记为已见，
    /// 同一协议消息因此只入选一次；无远端 ID 的纯本地消息直接参与结果，不做跨页去重。
    pub fn local_hit(&mut self, chat: &Chat, room: &Room, msg: &Message) -> Option<Hit> {
        if msg.system
            || msg.hidden
            || msg.visibility.redaction().is_some()
            || !self.dates.accepts(msg.timestamp_ms)
            || !matches_keyword(&self.needle, &msg.text, msg.file.as_deref())
        {
            return None;
        }
        let by_name = || !self.name.is_empty() && msg.author.to_lowercase().contains(&self.name);
        let sender_matches = match self.sender_id {
            Some(id) => msg.sender_id == id || (chat.is_demo() && msg.sender_id == 0 && by_name()),
            None => self.name.is_empty() || by_name(),
        };
        if !sender_matches
            || (!msg.remote_id.is_empty()
                && (self.blocked(chat, room.remote_id, &msg.remote_id)
                    || !self.seen.insert((room.remote_id, msg.remote_id.clone()))))
        {
            return None;
        }
        Some(Hit::local(room, msg, &self.keyword))
    }
}

impl Archive {
    /// 改变范围时丢弃旧结果和在途请求，保留关键词、日期和会话类型。
    pub fn reset_results(&mut self) {
        *self = Self {
            form: std::mem::take(&mut self.form),
            ..Self::default()
        };
    }

    pub fn running(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn started(&self) -> bool {
        self.query.is_some()
    }

    /// 用户中止时只丢弃在途请求的接收资格并禁止继续翻页；已展示结果和冻结条件仍保留，
    /// 网络任务不会因这里被强制取消，迟到回包因不再匹配而在入口被忽略。没有在途请求时无操作。
    pub fn stop(&mut self) {
        if self.waiting.take().is_some() {
            self.stopped = true;
            self.more = false;
        }
    }

    /// 结算当前在途请求为失败并保存可展示原因；不清空已展示结果或冻结查询，便于用户修改条件后重试。
    pub fn fail(&mut self, reason: impl Into<String>) {
        self.waiting = None;
        self.error = Some(reason.into());
    }

    /// 按消息时间从新到旧稳定排列当前结果；同一时间的相对顺序保持不变。
    pub fn sort(&mut self) {
        self.results.sort_by_key(|h| std::cmp::Reverse(h.time));
    }

    fn start(&mut self, chat: &Chat, index: usize, tab: Tab) -> Result<(), &'static str> {
        let mut query = Query::new(chat, index, tab, &self.form)?;
        self.results.clear();
        self.more = false;
        self.stopped = false;
        let rooms = if query.room.is_some() {
            std::slice::from_ref(&chat.rooms[index])
        } else {
            &chat.rooms
        };
        for room in rooms {
            if (room.account != query.account && !chat.is_demo())
                || !query.room_filter.accepts(room.group)
            {
                continue;
            }
            let older = if chat.is_demo() {
                demo_older_messages(room)
            } else {
                Vec::new()
            };
            for msg in room.messages.iter().rev().chain(older.iter().rev()) {
                if let Some(hit) = query.local_hit(chat, room, msg) {
                    self.results.push(hit);
                }
            }
        }
        self.sort();
        self.query = Some(Box::new(query));
        Ok(())
    }
}

pub fn state(lookup: &mut Lookup, tab: Tab) -> &mut Archive {
    match tab {
        Tab::Room => &mut lookup.archive,
        Tab::Global => &mut lookup.global,
        Tab::Sender => &mut lookup.sender,
        Tab::Roam => unreachable!(),
    }
}

/// 提交新查询（`more=false`）或为同一快照追加下一页（`more=true`）。
///
/// 追加只在仍有下一页且没有在途请求时有效；它沿用冻结条件、去重与遮蔽表，不读取后来编辑的表单。
/// 新查询先校验条件并建立快照，离线时仅扫描本地可见消息，在线时再派发网络请求；参数无效则记录
/// 错误而不派发。目标会话不存在时静默返回；结果只写入检索状态，不改聊天记录。
pub fn request(chat: &mut Chat, index: usize, tab: Tab, more: bool) {
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let current = state(&mut room.lookup, tab);
    if more && (!current.more || current.running()) {
        return;
    }
    // 暂借检索状态，其余会话和消息均原地读取。
    let mut search = std::mem::take(current);
    search.error = None;
    search.waiting = None;
    if !more && let Err(reason) = search.start(chat, index, tab) {
        search.fail(reason);
    } else if chat.is_live() {
        search.dispatch(chat, index);
    }
    *state(&mut chat.rooms[index].lookup, tab) = search;
}

fn demo_older_messages(room: &Room) -> Vec<Message> {
    let mut older = Room {
        id: room.id,
        remote_id: room.remote_id,
        account: room.account,
        name: room.name.clone(),
        group: room.group,
        ..Default::default()
    };
    if room.has_older
        && let Some(first) = room.messages.first()
    {
        older.messages.push(Message {
            id: first.id,
            timestamp_ms: first.timestamp_ms,
            ..Default::default()
        });
        for _ in 0..20 {
            crate::app::demo::load_older(&mut older);
            if !older.has_older {
                break;
            }
        }
        older.messages.pop();
    }
    older.messages
}
