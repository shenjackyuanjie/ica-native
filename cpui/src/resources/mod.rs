//! QQ 验证请求、收藏与闪传。
//!
//! 三个视图共用一扇窗口：验证请求按账号分组，处理只发给该请求所属账号；
//! 收藏与闪传是只读查询，绑定当前账号，正文按纯文本显示，不打开外链、不下载。
//! 所有下发的动作都在窗口闭包结束后执行，渲染期间不改动对话状态。

pub mod browse;
pub mod requests;
mod view;

#[cfg(test)]
mod tests;

use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::Chat;
use crate::resources::browse::{Browser, Owner, Query};
use crate::resources::requests::Requests;
use cpui::{AppControl, Ui};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::oneshot;

pub const DIALOG: &str = "ica-resources";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Requests,
    Favorites,
    Flash,
}

/// 待确认的处理动作：同一行先变成确认提示，确认后才下发。
pub struct Asking {
    pub account: usize,
    pub flag: String,
    pub accept: bool,
}

/// 窗口闭包期间只能记录意图，闭包结束后统一执行。
pub enum Action {
    Refresh,
    Ask {
        account: usize,
        flag: String,
        accept: bool,
    },
    CancelAsk,
    Handle {
        account: usize,
        flag: String,
        accept: bool,
    },
    Query(Query),
}

#[derive(Default)]
pub struct Resources {
    pub tab: Tab,
    pub requests: Requests,
    pub browse: Browser,
    open: bool,
    opening: bool,
    pub asking: Option<Asking>,
}

impl Resources {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {}

    pub fn reset(&mut self, account: usize, _removed: bool) {
        self.requests.reset(account);
        self.browse.reset(account);
        if self
            .asking
            .as_ref()
            .is_some_and(|asking| asking.account == account)
        {
            self.asking = None;
        }
    }
}

/// 供菜单接入：只打开窗口，不连接 Bridge、不主动发起任何请求。
pub fn open(chat: &mut Chat) {
    chat.resources.open = true;
    chat.resources.opening = true;
}

/// 只消费验证消息相关事件。连接序号直接定位账号，再用 UIN 核对当前登录身份：
/// 重新登录后同一序号可能换了账号，旧代际的回执不能写进新列表。
pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let name = event.name();
    if !matches!(
        name,
        "setSystemMessages" | "handleRequest" | "sendAddRequest" | "commandFailed"
    ) {
        return;
    }
    let Ok(account) = event.bridge_key.parse::<usize>() else {
        return;
    };
    if chat.account_uid(account) != Some(uin) {
        return;
    }
    let payload = event.payload();
    // 推送类事件是 socket 参数数组，快照则是对 `getSystemMsg` ACK 的再包装。
    let data = if name == "setSystemMessages" {
        unwrap_snapshot(payload)
    } else {
        payload.get(0).unwrap_or(payload)
    };
    chat.resources.requests.receive(account, name, data);
}

/// `getSystemMsg` 的 ACK 可能包一层 `[[请求…]]` 或 `[{flag: 请求}]`；
/// 只有单元素包装才剥掉，单条请求与直接给出的列表都原样保留。
fn unwrap_snapshot(value: &Value) -> &Value {
    match value.as_array().map(Vec::as_slice) {
        Some([only]) if only.is_array() || only.is_object() => only,
        _ => value,
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let opening = std::mem::take(&mut chat.resources.opening);
    if opening {
        ui.open_dialog(DIALOG);
    }
    if !chat.resources.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    }
    let accounts = account_labels(chat);
    let owner = current_owner(chat);
    chat.resources.browse.rebind(owner);
    let mut actions = Vec::new();
    poll(ui, chat, &mut actions);
    view::show_main(ui, chat, &accounts, &mut actions);
    for action in actions {
        run(ui, chat, action);
    }
    if !opening && !ui.is_dialog_open(DIALOG) {
        chat.resources.open = false;
        chat.resources.asking = None;
        chat.resources.browse.rebind(None);
    }
}

/// 查询结果只在窗口打开时轮询；等待期间保持重绘，避免回包沉到下一次输入。
fn poll(ui: &mut Ui<'_>, chat: &mut Chat, actions: &mut Vec<Action>) {
    let browser = &mut chat.resources.browse;
    if let Some(next) = browser.poll() {
        actions.push(Action::Query(next));
    } else if browser.pending() {
        ui.request_repaint_after(Duration::from_millis(120));
    }
}

fn run(ui: &mut Ui<'_>, chat: &mut Chat, action: Action) {
    match action {
        Action::Refresh => refresh(ui, chat),
        Action::Ask {
            account,
            flag,
            accept,
        } => {
            chat.resources.asking = Some(Asking {
                account,
                flag,
                accept,
            });
        }
        Action::CancelAsk => chat.resources.asking = None,
        Action::Handle {
            account,
            flag,
            accept,
        } => {
            chat.resources.asking = None;
            match submit(chat, account, &flag, accept) {
                Ok(()) => {
                    ui.toast(if accept {
                        "已提交同意请求"
                    } else {
                        "已提交拒绝请求"
                    })
                    .success();
                }
                Err(error) => {
                    ui.toast(error).warning();
                }
            }
        }
        Action::Query(query) => send_query(ui, chat, query),
    }
}
/// 只读刷新：逐个已连接账号发 `getSystemMsg`。
fn refresh(ui: &mut Ui<'_>, chat: &mut Chat) {
    if chat.bridge.is_none() {
        ui.toast("离线演示不连接 Bridge").warning();
        return;
    }
    let accounts = chat.accounts();
    let mut sent = 0usize;
    for account in accounts {
        let Some(_) = chat.account_uid(account) else {
            chat.resources.requests.fail(account, "该账号当前未连接");
            continue;
        };
        chat.resources.requests.begin(account);
        if chat
            .dispatch_account(account, IcaCommand::GetSystemMsg)
            .is_ok()
        {
            sent += 1;
        } else {
            chat.resources
                .requests
                .fail(account, "命令通道已关闭，刷新未提交");
        }
    }
    if sent == 0 {
        ui.toast("没有可刷新的账号").warning();
    }
}

/// 提交一条验证请求。账号校验、重复提交与失败回退都在这里收口。
fn submit(chat: &mut Chat, account: usize, flag: &str, accept: bool) -> Result<(), &'static str> {
    chat.account_uid(account)
        .ok_or("该账号当前未连接，请求未提交")?;
    let request_type = chat.resources.requests.prepare(account, flag)?;
    let sent = chat
        .dispatch_account(
            account,
            IcaCommand::HandleRequest {
                request_type,
                flag: flag.to_owned(),
                accept,
            },
        )
        .is_ok();
    chat.resources.requests.settle(account, flag, accept, sent);
    if sent {
        Ok(())
    } else {
        Err("提交失败，可重试")
    }
}

fn send_query(ui: &mut Ui<'_>, chat: &mut Chat, query: Query) {
    if chat.bridge.is_none() {
        chat.resources.browse.fail("离线演示不连接 Bridge");
        return;
    }
    let Some(owner) = current_owner(chat) else {
        chat.resources.browse.fail("请先打开一个已连接的账号");
        return;
    };
    let (event, request) = query.request();
    let (result_tx, rx) = oneshot::channel();
    if chat
        .dispatch_account(
            owner.account,
            IcaCommand::QueryResource {
                event,
                request,
                result_tx,
            },
        )
        .is_err()
    {
        chat.resources.browse.fail("命令通道已关闭，查询未提交");
        return;
    }
    chat.resources.browse.begin(owner, query, rx);
    ui.request_repaint_after(Duration::from_millis(120));
}

/// 当前选中的账号；没有会话时退回第一个已连接账号。
fn current_owner(chat: &Chat) -> Option<Owner> {
    let account = chat
        .rooms
        .get(chat.selected)
        .map(|room| room.account)
        .or_else(|| chat.accounts().into_iter().next())?;
    Some(Owner {
        account,
        uin: chat.account_uid(account)?,
    })
}

fn account_labels(chat: &Chat) -> Vec<(usize, String)> {
    chat.accounts()
        .into_iter()
        .map(|account| {
            let label = chat
                .bridge
                .as_ref()
                .map_or_default(|bridge| bridge.account_label(account));
            let label = if label.trim().is_empty() {
                format!("账号 {account}")
            } else {
                label
            };
            (account, label)
        })
        .collect()
}

pub fn owner_label(owner: Option<Owner>, accounts: &[(usize, String)]) -> Option<&str> {
    let owner = owner?;
    accounts
        .iter()
        .find(|(account, _)| *account == owner.account)
        .map(|(_, label)| label.as_str())
}
