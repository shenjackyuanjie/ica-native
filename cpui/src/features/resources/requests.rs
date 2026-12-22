//! 好友与入群验证请求。
//!
//! Bridge 只在上报失败时回 `commandFailed`，`handleRequest` 没有成功 ACK，因此每行的
//! 状态在提交后立即进入「已提交」，收到失败回执再退回可重试；重复提交由该状态拦住。
//! 请求按账号存放，处理只允许发给该请求所属账号。

use crate::ica::types::room::JoinRequestRoom;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

/// 一条待处理请求的处理状态。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// 可提交。
    #[default]
    Idle,
    /// 已提交；布尔值是与否为同意。此时隐藏操作按钮，避免重复提交。
    Done(bool),
    /// 提交失败，可重试。
    Failed(&'static str),
}

/// 请求类型，只影响标题与展示字段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Friend,
    GroupInvite,
    GroupApply,
    Other,
}

impl Kind {
    fn of(request_type: &str, sub_type: &str) -> Self {
        match request_type {
            "group" if sub_type == "invite" => Self::GroupInvite,
            "group" => Self::GroupApply,
            "friend" => Self::Friend,
            _ => Self::Other,
        }
    }
}

/// 一条可直接回传的验证请求。`flag` 是与 Bridge 对账的唯一键。
#[derive(Clone, Debug)]
pub struct Request {
    pub flag: String,
    pub kind: Kind,
    /// 提交时原样回传给 Bridge 的类型；为空表示无法处理。
    pub request_type: String,
    pub user_id: i64,
    pub nickname: String,
    pub group_id: Option<i64>,
    pub group_name: String,
    pub comment: String,
    pub tips: String,
    pub source: String,
    pub time: i64,
    pub state: State,
}

impl Request {
    /// 缺 `flag` 的请求无法回传处理结果，直接丢弃。
    fn parse(value: &Value, fallback_flag: Option<&str>) -> Option<Self> {
        let raw = JoinRequestRoom::deserialize(value).ok()?;
        let flag = match raw.flag.trim() {
            "" => fallback_flag.unwrap_or_default().trim().to_owned(),
            flag => flag.to_owned(),
        };
        if flag.is_empty() {
            return None;
        }
        let request_type = if raw.request_type.trim().is_empty() {
            raw.post_type.trim()
        } else {
            raw.request_type.trim()
        }
        .to_owned();
        Some(Self {
            kind: Kind::of(&request_type, raw.sub_type.trim()),
            request_type,
            flag,
            user_id: raw.user_id,
            nickname: raw.nickname.trim().to_owned(),
            group_id: raw.group_id.filter(|id| *id != 0),
            group_name: raw.group_name.trim().to_owned(),
            comment: raw.comment.trim().to_owned(),
            tips: raw.tips.trim().to_owned(),
            source: raw.source.trim().to_owned(),
            time: raw.time,
            state: State::Idle,
        })
    }

    pub fn title(&self) -> &'static str {
        match self.kind {
            Kind::Friend => "好友请求",
            Kind::GroupInvite => "邀请加入群",
            Kind::GroupApply => "申请加入群",
            Kind::Other => "验证请求",
        }
    }

    /// 申请人：昵称（QQ 号）。
    pub fn who(&self) -> String {
        let name = if self.nickname.is_empty() {
            "未提供昵称"
        } else {
            self.nickname.as_str()
        };
        match self.user_id {
            id if id > 0 => format!("{name}（{id}）"),
            _ => name.to_owned(),
        }
    }

    /// 群名（群号）；好友请求没有目标群。
    pub fn target(&self) -> Option<String> {
        let name = self.group_name.trim();
        match (name.is_empty(), self.group_id) {
            (true, None) => None,
            (true, Some(id)) => Some(id.to_string()),
            (false, None) => Some(name.to_owned()),
            (false, Some(id)) => Some(format!("{name}（{id}）")),
        }
    }
}

/// 一个账号的验证消息列表。
pub struct Inbox {
    pub list: Vec<Request>,
    pub loading: bool,
    pub error: Option<&'static str>,
    pub note: Option<&'static str>,
    /// Bridge 分组的展开状态；刷新保留，账号断开时随收件箱丢弃。
    pub expanded: bool,
}

impl Default for Inbox {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            loading: false,
            error: None,
            note: None,
            expanded: true,
        }
    }
}

impl Inbox {
    /// 新快照沿用同 `flag` 的处理状态：刷新不能让已提交的请求重新出现按钮。
    fn replace(&mut self, list: Vec<Request>) {
        let previous: BTreeMap<String, State> = self
            .list
            .drain(..)
            .map(|request| (request.flag, request.state))
            .collect();
        let mut list = list;
        for request in &mut list {
            if let Some(state) = previous.get(&request.flag) {
                request.state = state.clone();
            }
        }
        list.sort_by_key(|request| std::cmp::Reverse(request.time));
        self.list = list;
    }

    fn upsert(&mut self, request: Request) {
        match self.list.iter_mut().find(|kept| kept.flag == request.flag) {
            Some(kept) => {
                let state = kept.state.clone();
                *kept = request;
                kept.state = state;
            }
            None => self.list.push(request),
        }
        self.list
            .sort_by_key(|request| std::cmp::Reverse(request.time));
    }

    fn find(&mut self, flag: &str) -> Option<&mut Request> {
        self.list.iter_mut().find(|request| request.flag == flag)
    }
}

/// 全部账号的验证消息；按账号排序，便于稳定显示。
#[derive(Default)]
pub struct Requests {
    inboxes: BTreeMap<usize, Inbox>,
}

impl Requests {
    #[cfg(test)]
    pub fn inbox(&self, account: usize) -> Option<&Inbox> {
        self.inboxes.get(&account)
    }

    /// 按账号顺序遍历已有列表，供分组显示并更新各组的展开状态。
    pub fn inboxes_mut(&mut self) -> impl Iterator<Item = (usize, &mut Inbox)> {
        self.inboxes
            .iter_mut()
            .map(|(account, inbox)| (*account, inbox))
    }

    /// 标记该账号正在刷新验证消息并清除上次错误；保留现有列表与提交状态，直到新快照结算。
    pub fn begin(&mut self, account: usize) {
        let inbox = self.inboxes.entry(account).or_default();
        inbox.loading = true;
        inbox.error = None;
    }

    /// 记录该账号收件箱的加载/操作错误：结束加载并保存可展示原因，不清空旧列表或已提交状态。
    pub fn fail(&mut self, account: usize, error: &'static str) {
        let inbox = self.inboxes.entry(account).or_default();
        inbox.loading = false;
        inbox.error = Some(error);
    }

    /// 提交前校验：请求仍在列表里、尚未提交过、带回传类型。
    pub fn prepare(&mut self, account: usize, flag: &str) -> Result<String, &'static str> {
        let inbox = self
            .inboxes
            .get_mut(&account)
            .ok_or("该账号没有加载验证消息")?;
        let request = inbox.find(flag).ok_or("该请求已不在列表中，请刷新")?;
        if let State::Done(_) = request.state {
            return Err("该请求已提交，请刷新列表确认");
        }
        if request.request_type.is_empty() {
            return Err("该请求缺少类型，无法处理");
        }
        Ok(request.request_type.clone())
    }

    /// 记录一次处理动作的派发结果：只有 `sent=true` 才锁为 [`State::Done`]（并记住同意与否），
    /// 否则退回可重试的 [`State::Failed`]。同时清除列表错误并写入结果提示；
    /// 账号或请求已消失则忽略。
    pub fn settle(&mut self, account: usize, flag: &str, accept: bool, sent: bool) {
        let Some(inbox) = self.inboxes.get_mut(&account) else {
            return;
        };
        let Some(request) = inbox.find(flag) else {
            return;
        };
        request.state = if sent {
            State::Done(accept)
        } else {
            State::Failed("提交失败，可重试")
        };
        inbox.error = None;
        inbox.note = Some(if sent {
            "已提交处理请求，请刷新核对结果"
        } else {
            "处理请求未提交，可重试"
        });
    }

    /// 丢弃该账号整个验证收件箱，含分组展开和请求处理状态；其它账号互不影响。
    pub fn reset(&mut self, account: usize) {
        self.inboxes.remove(&account);
    }

    /// 解析 `setSystemMessages` 快照：数组逐项解析，`{flag: 请求}` 对象用键兜底 flag。
    ///
    /// 有效快照整体替换列表但按 `flag` 继承已提交/失败状态，避免刷新后重复操作；格式错误只记录
    /// 错误并保留旧列表。`handleRequest`/`sendAddRequest` 按同一键增补且保留状态；处理失败回执只把
    /// 对应 `flag` 退回可重试，迟到或未知键不影响其它账号。
    pub fn receive(&mut self, account: usize, name: &str, data: &Value) {
        match name {
            "setSystemMessages" => {
                let parsed = parse_snapshot(data);
                let inbox = self.inboxes.entry(account).or_default();
                inbox.loading = false;
                match parsed {
                    Ok(list) => {
                        inbox.replace(list);
                        inbox.error = None;
                        inbox.note = None;
                    }
                    Err(error) => inbox.error = Some(error),
                }
            }
            "handleRequest" | "sendAddRequest" => {
                let Some(request) = Request::parse(data, None) else {
                    return;
                };
                let inbox = self.inboxes.entry(account).or_default();
                if name == "sendAddRequest" {
                    inbox.note = Some("收到新的验证消息");
                }
                inbox.upsert(request);
            }
            "commandFailed" => match data["kind"].as_str() {
                Some("getSystemMsg") => {
                    let inbox = self.inboxes.entry(account).or_default();
                    inbox.loading = false;
                    inbox.error = Some("刷新验证消息失败，请检查连接后重试");
                }
                Some("handleRequest") => {
                    let Some(flag) = data["flag"].as_str() else {
                        return;
                    };
                    let inbox = self.inboxes.entry(account).or_default();
                    let Some(request) = inbox.find(flag) else {
                        return;
                    };
                    request.state = State::Failed("提交失败，可重试");
                    inbox.error = Some("处理请求失败，请核对后在列表中重试");
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// 同一 `flag` 只保留一条，异常重复项以后到的为准。
/// 快照可能是请求数组、单条请求或 `{flag: 请求}` 映射，三种形状都接受。
fn parse_snapshot(value: &Value) -> Result<Vec<Request>, &'static str> {
    let mut requests: Vec<Request> = Vec::new();
    let mut push =
        |request: Request| match requests.iter_mut().find(|kept| kept.flag == request.flag) {
            Some(kept) => *kept = request,
            None => requests.push(request),
        };
    let rows = match value {
        Value::Array(items) => items.iter().map(|item| (item, None)).collect::<Vec<_>>(),
        // 顶层带字符串 `flag` 的对象是单条请求；`{flag: 请求}` 才是快照映射。
        Value::Object(map) if map.get("flag").and_then(Value::as_str).is_some() => {
            vec![(value, None)]
        }
        Value::Object(items) => items
            .iter()
            .map(|(flag, item)| (item, Some(flag.as_str())))
            .collect(),
        _ => return Err("验证消息格式无效，请刷新"),
    };
    if rows.is_empty() {
        return Ok(requests);
    }
    for (item, flag) in rows {
        if let Some(request) = Request::parse(item, flag) {
            push(request);
        }
    }
    if requests.is_empty() {
        return Err("验证消息无法解析，请刷新");
    }
    Ok(requests)
}
