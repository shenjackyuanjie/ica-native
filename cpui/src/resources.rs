//! QQ 验证请求、收藏与闪传。
//!
//! 三个视图共用一扇窗口：验证请求按账号分组，处理只发给该请求所属账号；
//! 收藏与闪传是只读查询，绑定当前账号，正文按纯文本显示，不打开外链、不下载。
//! 所有下发的动作都在窗口闭包结束后执行，渲染期间不改动对话状态。

#[cfg(test)]
#[path = "resources/tests/mod.rs"]
mod tests;

mod browse;
mod requests;

use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::Chat;
use browse::{Browser, Owner, Query};
use cpui::{AppControl, Ui};
use requests::{Kind, Request, Requests, State};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::oneshot;

const DIALOG: &str = "ica-resources";
/// 闪传分享链接、分享码或文件集 ID 的输入上限。
const MAX_INPUT: usize = 2048;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Requests,
    Favorites,
    Flash,
}

/// 待确认的处理动作：同一行先变成确认提示，确认后才下发。
struct Asking {
    account: usize,
    flag: String,
    accept: bool,
}

/// 窗口闭包期间只能记录意图，闭包结束后统一执行。
enum Action {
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
    asking: Option<Asking>,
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
    show_main(ui, chat, &accounts, &mut actions);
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

fn show_main(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    accounts: &[(usize, String)],
    actions: &mut Vec<Action>,
) {
    let online = chat.bridge.is_some();
    let owner = chat.resources.browse.owner();
    let height = (ui.window_size().1 - 200.0).clamp(280.0, 560.0);
    let resources = &mut chat.resources;
    ui.dialog(DIALOG)
        .title("QQ 验证请求 · 收藏 · 闪传")
        .children(|ui| {
            ui.column().w(540).h(height).gap(10).children(|ui| {
                let _ = ui
                    .segmented(&mut resources.tab)
                    .w_fill()
                    .aria_label("资源视图")
                    .children(|group| {
                        group.item(Tab::Requests, "验证请求");
                        group.item(Tab::Favorites, "QQ 收藏");
                        group.item(Tab::Flash, "QQ 闪传");
                    });
                match resources.tab {
                    Tab::Requests => show_requests(ui, resources, accounts, online, actions),
                    Tab::Favorites => {
                        show_favorites(ui, resources, owner, accounts, online, actions)
                    }
                    Tab::Flash => show_flash(ui, resources, owner, accounts, online, actions),
                }
            });
        });
}

fn show_requests(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    accounts: &[(usize, String)],
    online: bool,
    actions: &mut Vec<Action>,
) {
    let danger = ui.theme().danger;
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if ui
            .button("刷新验证消息")
            .outline()
            .small()
            .disabled(!online)
            .clicked()
        {
            actions.push(Action::Refresh);
        }
        if !online {
            ui.text("离线演示不连接 Bridge").text_sm().muted();
        }
        ui.spacer();
    });
    ui.scroll().fill().gap(8).children(|ui| {
        let mut shown = false;
        for (account, inbox) in resources.requests.inboxes() {
            shown = true;
            let label = accounts
                .iter()
                .find(|(id, _)| *id == account)
                .map(|(_, label)| label.as_str())
                .unwrap_or("该账号已断开");
            ui.column().w_fill().gap(6).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(format!("{label} · {} 条", inbox.list.len()))
                        .font_medium()
                        .truncate();
                    if inbox.loading {
                        ui.text("查询中…").text_sm().muted();
                    }
                    ui.spacer();
                });
                if let Some(error) = inbox.error {
                    ui.text(error).text_sm().text_color(danger);
                }
                if inbox.list.is_empty() && !inbox.loading {
                    ui.text("没有待处理的验证请求。").text_sm().muted();
                }
                for request in &inbox.list {
                    let asking = resources
                        .asking
                        .as_ref()
                        .filter(|asking| asking.account == account && asking.flag == request.flag);
                    show_request_row(ui, account, label, request, asking, online, actions);
                }
            });
        }
        if !shown {
            ui.text("还没有读取验证消息；点上方按钮获取列表。")
                .text_sm()
                .muted();
        }
    });
}

fn show_request_row(
    ui: &mut Ui<'_>,
    account: usize,
    label: &str,
    request: &Request,
    asking: Option<&Asking>,
    online: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    let ready = online && !request.request_type.is_empty();
    ui.key(("request", account, request.flag.as_str()), |ui| {
        ui.column()
            .w_fill()
            .p(8)
            .gap(4)
            .rounded(8)
            .bg(theme.muted)
            .children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(request.title()).font_medium();
                    if let Some(target) = request.target() {
                        ui.text(target).text_sm().muted().truncate();
                    }
                });
                ui.text(format!("申请人：{}", request.who())).text_sm();
                if request.kind == Kind::Friend && !request.source.is_empty() {
                    ui.text(format!("来源：{}", request.source))
                        .text_sm()
                        .muted();
                }
                if !request.comment.is_empty() {
                    ui.text(format!("附言：{}", request.comment)).text_sm();
                }
                if !request.tips.is_empty() {
                    ui.text(format!("提示：{}", request.tips)).text_sm().muted();
                }
                if let State::Failed(reason) = &request.state {
                    ui.text(*reason).text_sm().text_color(theme.danger);
                }
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    match (&request.state, asking) {
                        (State::Done(accept), _) => {
                            let verb = if *accept { "同意" } else { "拒绝" };
                            ui.text(format!("已提交{verb}，刷新后核对结果"))
                                .text_sm()
                                .muted();
                        }
                        (_, Some(asking)) => {
                            let verb = if asking.accept { "同意" } else { "拒绝" };
                            ui.text(format!("确认{verb}这条请求？"))
                                .text_sm()
                                .text_color(theme.accent);
                            if ui
                                .button(format!("确认{verb}"))
                                .primary()
                                .small()
                                .disabled(!ready)
                                .clicked()
                            {
                                actions.push(Action::Handle {
                                    account,
                                    flag: request.flag.clone(),
                                    accept: asking.accept,
                                });
                            }
                            if ui.button("取消").ghost().small().clicked() {
                                actions.push(Action::CancelAsk);
                            }
                        }
                        (State::Idle, None) | (State::Failed(_), None) => {
                            let retry = matches!(request.state, State::Failed(_));
                            let (agree, refuse) = if retry {
                                ("重试同意", "重试拒绝")
                            } else {
                                ("同意", "拒绝")
                            };
                            if ui
                                .button(agree)
                                .primary()
                                .small()
                                .disabled(!ready)
                                .clicked()
                            {
                                ask(actions, account, request, true);
                            }
                            if ui
                                .button(refuse)
                                .outline()
                                .small()
                                .disabled(!ready)
                                .clicked()
                            {
                                ask(actions, account, request, false);
                            }
                            if request.request_type.is_empty() {
                                ui.text("该请求缺少类型，无法处理").text_sm().muted();
                            }
                        }
                    }
                    ui.spacer();
                });
                ui.text(format!("账号 {label} · flag {}", request.flag))
                    .text_sm()
                    .muted()
                    .truncate();
            });
    });
}
fn ask(actions: &mut Vec<Action>, account: usize, request: &Request, accept: bool) {
    actions.push(Action::Ask {
        account,
        flag: request.flag.clone(),
        accept,
    });
}
fn show_favorites(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    owner: Option<Owner>,
    accounts: &[(usize, String)],
    online: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    let busy = resources.browse.pending();
    let ready = online && owner.is_some() && !busy;
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if ui
            .button("读取／刷新收藏")
            .outline()
            .small()
            .disabled(!ready)
            .clicked()
        {
            actions.push(Action::Query(Query::Favorites(0)));
        }
        if resources.browse.has_more
            && ui
                .button("加载更多")
                .outline()
                .small()
                .disabled(!ready)
                .clicked()
        {
            actions.push(Action::Query(Query::Favorites(
                resources.browse.next_offset,
            )));
        }
        if !resources.browse.favorites.is_empty() {
            ui.text(format!("已列出 {} 条", resources.browse.favorites.len()))
                .text_sm()
                .muted();
        }
        ui.spacer();
        if busy {
            ui.text("查询中…").text_sm().muted();
        }
    });
    if let Some(label) = owner_label(owner, accounts) {
        ui.text(format!("查询账号：{label}")).text_sm().muted();
    }
    if let Some(error) = &resources.browse.error {
        ui.text(error).text_sm().text_color(theme.danger);
    }
    if let Some(note) = resources.browse.note {
        ui.text(note).text_sm().muted();
    }
    ui.scroll().fill().gap(4).children(|ui| {
        if resources.browse.favorites.is_empty() {
            ui.text("没有可显示的收藏；点上方按钮获取列表。")
                .text_sm()
                .muted();
            return;
        }
        for item in &resources.browse.favorites {
            let star = if item.star_mark == Some(true) {
                "★ "
            } else {
                ""
            };
            let label = format!("{star}[{}] {}", item.kind_text(), item.summary_text());
            let selected = resources.browse.selected.as_deref() == Some(item.cid.as_str());
            let button = ui.button(label).small().w_fill().disabled(!ready);
            let button = if selected {
                button.primary()
            } else {
                button.outline()
            };
            if button.clicked() {
                actions.push(Action::Query(Query::Detail(item.cid.clone())));
            }
        }
    });
    let Some(detail) = &resources.browse.detail else {
        return;
    };
    ui.column()
        .w_fill()
        .p(8)
        .gap(4)
        .rounded(8)
        .bg(theme.muted)
        .children(|ui| {
            ui.text(format!(
                "{} · {}",
                detail.collection.kind_text(),
                detail.collection.summary_text()
            ))
            .font_medium()
            .truncate();
            match detail.text() {
                Some(text) => {
                    ui.scroll().h(140).fill().children(|ui| {
                        ui.text(text).text_sm().selectable();
                    });
                    if ui.button("复制正文").ghost().small().clicked() {
                        ui.copy_text(text);
                        ui.toast("已复制正文");
                    }
                }
                None => {
                    ui.text("此条目没有可显示的纯文本正文；不会打开外链或下载附件。")
                        .text_sm()
                        .muted();
                }
            }
        });
}

fn show_flash(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    owner: Option<Owner>,
    accounts: &[(usize, String)],
    online: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    let busy = resources.browse.pending();
    let ready = online && owner.is_some() && !busy;
    ui.text_input(&mut resources.browse.input)
        .placeholder("分享链接、分享码或文件集 ID")
        .aria_label("闪传分享链接或文件集 ID")
        .max_length(MAX_INPUT)
        .w_fill();
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let input = resources.browse.input.trim().to_owned();
        if ui
            .button("打开闪传")
            .primary()
            .small()
            .disabled(!ready || input.is_empty())
            .clicked()
        {
            actions.push(Action::Query(Query::Resolve(input)));
        }
        if let Some(label) = owner_label(owner, accounts) {
            ui.text(format!("查询账号：{label}")).text_sm().muted();
        }
        ui.spacer();
        if busy {
            ui.text("查询中…").text_sm().muted();
        }
    });
    if let Some(error) = &resources.browse.error {
        ui.text(error).text_sm().text_color(theme.danger);
    }
    if let Some(note) = resources.browse.note {
        ui.text(note).text_sm().muted();
    }
    let Some(id) = resources.browse.fileset.clone() else {
        ui.text("还没有打开闪传目录。").text_sm().muted();
        return;
    };
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let folder = resources
            .browse
            .folders
            .last()
            .map_or("根目录", |(_, name)| name.as_str())
            .to_owned();
        ui.text(format!("{folder} · {} 项", resources.browse.files.len()))
            .text_sm()
            .muted()
            .truncate();
        ui.spacer();
        let can_up = !resources.browse.folders.is_empty();
        if ui
            .button("上一级")
            .outline()
            .small()
            .disabled(!ready || !can_up)
            .clicked()
        {
            let mut folders = resources.browse.folders.clone();
            folders.pop();
            actions.push(Action::Query(Query::Directory {
                id: id.clone(),
                folders,
            }));
        }
        if ui
            .button("刷新目录")
            .ghost()
            .small()
            .disabled(!ready)
            .clicked()
        {
            actions.push(Action::Query(Query::Directory {
                id: id.clone(),
                folders: resources.browse.folders.clone(),
            }));
        }
    });
    ui.scroll().fill().gap(4).children(|ui| {
        if resources.browse.files.is_empty() {
            ui.text("当前目录为空。").text_sm().muted();
        }
        for file in &resources.browse.files {
            if file.is_dir {
                // Bridge 偶尔把父目录也列进来；已在路径上的目录不可再进入。
                let valid = !file.cli_fileid.is_empty()
                    && !resources
                        .browse
                        .folders
                        .iter()
                        .any(|(id, _)| id == &file.cli_fileid);
                if ui
                    .button(format!("目录 › {}", file.name))
                    .ghost()
                    .small()
                    .w_fill()
                    .disabled(!ready || !valid)
                    .clicked()
                {
                    let mut folders = resources.browse.folders.clone();
                    folders.push((file.cli_fileid.clone(), file.name.clone()));
                    actions.push(Action::Query(Query::Directory {
                        id: id.clone(),
                        folders,
                    }));
                }
            } else {
                ui.text(format!("文件 · {}{}", file.name, file.size_text()))
                    .text_sm()
                    .truncate();
            }
        }
    });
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
                .map(|bridge| bridge.account_label(account))
                .unwrap_or_default();
            let label = if label.trim().is_empty() {
                format!("账号 {account}")
            } else {
                label
            };
            (account, label)
        })
        .collect()
}

fn owner_label(owner: Option<Owner>, accounts: &[(usize, String)]) -> Option<&str> {
    let owner = owner?;
    accounts
        .iter()
        .find(|(account, _)| *account == owner.account)
        .map(|(_, label)| label.as_str())
}
