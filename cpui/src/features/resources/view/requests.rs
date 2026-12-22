//! 验证请求视图：按 Bridge 折叠的请求卡片，以及确认、重试与取消按钮。

#[cfg(test)]
#[path = "tests/requests.rs"]
mod tests;

use crate::features::resources::requests::{Inbox, Kind, Request, State};
use crate::features::resources::{Action, Asking, Resources};
use cpui::Ui;

pub fn show(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    accounts: &[(usize, String)],
    online: bool,
    actions: &mut Vec<Action>,
) {
    toolbar(ui, online, actions);
    ui.scroll().fill().gap(8).children(|ui| {
        let mut shown = false;
        for (account, inbox) in resources.requests.inboxes_mut() {
            shown = true;
            let label = accounts
                .iter()
                .find(|(id, _)| *id == account)
                .map_or("该账号已断开", |(_, label)| label.as_str());
            let asking = resources
                .asking
                .as_ref()
                .filter(|asking| asking.account == account);
            ui.key(("request-bridge", account), |ui| {
                group(ui, account, inbox, label, asking, online, actions);
            });
        }
        if !shown {
            ui.text("还没有读取验证消息；点上方按钮获取列表。")
                .text_sm()
                .muted();
        }
    });
}

fn toolbar(ui: &mut Ui<'_>, online: bool, actions: &mut Vec<Action>) {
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
}

fn group(
    ui: &mut Ui<'_>,
    account: usize,
    inbox: &mut Inbox,
    label: &str,
    asking: Option<&Asking>,
    online: bool,
    actions: &mut Vec<Action>,
) {
    let danger = ui.theme().danger;
    let Inbox {
        list,
        loading,
        error,
        expanded,
        ..
    } = inbox;
    let status = if *loading { " · 查询中…" } else { "" };
    ui.collapsible(format!("{label} · {} 条{status}", list.len()))
        .open(expanded)
        .children(|ui| {
            if let Some(error) = *error {
                ui.text(error).text_sm().text_color(danger);
            }
            if list.is_empty() && !*loading {
                ui.text("没有待处理的验证请求。").text_sm().muted();
            }
            for request in list {
                let asking = asking.filter(|asking| asking.flag == request.flag);
                row(ui, account, label, request, asking, online, actions);
            }
        });
}
fn row(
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
                header(ui, request);
                details(ui, request, theme.danger);
                controls(ui, account, request, asking, ready, actions);
                ui.text(format!("账号 {label} · flag {}", request.flag))
                    .text_sm()
                    .muted()
                    .truncate();
            });
    });
}

fn header(ui: &mut Ui<'_>, request: &Request) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(request.title()).font_medium();
        if let Some(target) = request.target() {
            ui.text(target).text_sm().muted().truncate();
        }
    });
}

fn details(ui: &mut Ui<'_>, request: &Request, danger: cpui::Color) {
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
        ui.text(*reason).text_sm().text_color(danger);
    }
}

fn controls(
    ui: &mut Ui<'_>,
    account: usize,
    request: &Request,
    asking: Option<&Asking>,
    ready: bool,
    actions: &mut Vec<Action>,
) {
    let accent = ui.theme().accent;
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        match (&request.state, asking) {
            (State::Done(accept), _) => done_note(ui, *accept),
            (_, Some(asking)) => {
                asking_buttons(ui, account, request, asking, ready, accent, actions);
            }
            (State::Idle | State::Failed(_), None) => {
                let retry = matches!(request.state, State::Failed(_));
                decide_buttons(ui, account, request, ready, retry, actions);
                if request.request_type.is_empty() {
                    ui.text("该请求缺少类型，无法处理").text_sm().muted();
                }
            }
        }
        ui.spacer();
    });
}

fn done_note(ui: &mut Ui<'_>, accept: bool) {
    let verb = if accept { "同意" } else { "拒绝" };
    ui.text(format!("已提交{verb}，刷新后核对结果"))
        .text_sm()
        .muted();
}

fn asking_buttons(
    ui: &mut Ui<'_>,
    account: usize,
    request: &Request,
    asking: &Asking,
    ready: bool,
    accent: cpui::Color,
    actions: &mut Vec<Action>,
) {
    let verb = if asking.accept { "同意" } else { "拒绝" };
    ui.text(format!("确认{verb}这条请求？"))
        .text_sm()
        .text_color(accent);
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

fn decide_buttons(
    ui: &mut Ui<'_>,
    account: usize,
    request: &Request,
    ready: bool,
    retry: bool,
    actions: &mut Vec<Action>,
) {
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
}
fn ask(actions: &mut Vec<Action>, account: usize, request: &Request, accept: bool) {
    actions.push(Action::Ask {
        account,
        flag: request.flag.clone(),
        accept,
    });
}
