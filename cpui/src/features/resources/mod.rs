//! QQ 验证请求、收藏与闪传。
//!
//! 三个视图共用一扇窗口：验证请求按账号分组，处理只发给该请求所属账号；
//! 收藏是只读查询、正文只按纯文本显示；闪传下载按用户选的目录复用文件传输队列落盘。
//! 所有下发的动作都在窗口闭包结束后执行，渲染期间不改动对话状态。

pub mod browse;
pub mod requests;
mod view;

#[cfg(test)]
mod tests;

use crate::features::resources::browse::{Browser, FlashTarget, Owner, Query};
use crate::features::resources::requests::Requests;
use crate::ica::{BridgeEvent, IcaCommand, types::files::MessageFile};
use crate::model::Chat;
use cpui::{AppControl, FileDialog, FileDialogOutcome, Ui};
use serde_json::{Value, json};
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
    /// 闪传下载：先选保存目录，拿到下载地址后再逐个入队。
    Flash {
        files: Vec<Value>,
        prefix: String,
    },
    /// 提交新建收藏表单。
    FavoriteAdd,
    /// 用户已确认，删除当前选中的收藏。
    FavoriteDelete,
}

/// 等用户选目录的一次闪传下载。
///
/// 发起时就固化发起账号：`owner.account` 是派发命令用的账号序号，`owner.uin` 是登录代际，
/// 之后选目录、申请地址、入队都以它为准，不能改读「当前选中的账号」。
pub struct FlashPending {
    pub owner: Owner,
    /// 文件对话框的稳定键。
    pub key: u64,
    pub id: String,
    /// 列表回包里的原始条目，目录由 Bridge 递归展开。
    pub files: Vec<Value>,
    pub prefix: String,
}

/// 资源中心的统一状态：当前标签、按账号分组的验证请求、收藏/闪传浏览结果，以及需要用户确认的短暂动作。
/// 同一时刻只有一扇资源窗口，但数据仍按账号和发起时的登录身份归属；关闭窗口会丢弃未确认动作与
/// 等待选目录的闪传请求，不取消已经进入媒体传输队列的文件。
#[derive(Default)]
pub struct Resources {
    pub tab: Tab,
    pub requests: Requests,
    pub browse: Browser,
    open: bool,
    opening: bool,
    pub asking: Option<Asking>,
    pub pending_flash: Option<FlashPending>,
}

impl Resources {
    pub fn update(&mut self, _app: &mut AppControl<'_>) {}

    /// 账号断开或注销时撤销其验证请求、收藏/闪传结果与确认框，并取消归它所有的待选目录下载。
    ///
    /// 必须先按待处理项自己记录的账号判断，再重置浏览器状态（后者会清掉 owner）；若确有闪传待办被取消，
    /// 在浏览器中留下提示。仅清理该账号，不移除其它账号的列表、查询或下载意图。
    pub fn reset(&mut self, account: usize, _removed: bool) {
        // 先按 pending 自己记的账号作废，再清 browse：browse.reset 会把 owner 抹掉，
        // 之后就没法判断这个 pending 属于谁，旧文件集会被带回新账号。
        let dropped = self
            .pending_flash
            .as_ref()
            .is_some_and(|pending| pending.owner.account == account);
        if dropped {
            self.pending_flash = None;
        }
        self.requests.reset(account);
        self.browse.reset(account);
        if dropped {
            self.browse.note = Some("账号已断开，闪传下载已取消".to_owned());
        }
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

pub fn open_requests(chat: &mut Chat) {
    chat.resources.tab = Tab::Requests;
    open(chat);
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
    // 选好保存目录后申请下载地址；地址回来再入队，两步都在窗口打开时完成。
    flash_folder(ui, chat);
    enqueue_flash(ui, chat);
    if !opening && !ui.is_dialog_open(DIALOG) {
        chat.resources.open = false;
        chat.resources.asking = None;
        chat.resources.pending_flash = None;
        chat.resources.browse.rebind(None);
    }
}

/// 读「选择保存目录」的结果：选中就申请下载地址，取消则给出提示。
fn flash_folder(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(key) = chat
        .resources
        .pending_flash
        .as_ref()
        .map(|pending| pending.key)
    else {
        return;
    };
    match ui.file_dialog_outcome(("flash-download", key)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            let folder = paths.first().cloned();
            let Some(pending) = chat.resources.pending_flash.take() else {
                return;
            };
            let Some(folder) = folder else {
                chat.resources.browse.fail("没有选择保存目录");
                return;
            };
            // 选目录期间可能已经切号：仍按发起时的账号派发，不一致就作废。
            if current_owner(chat) != Some(pending.owner) {
                chat.resources.browse.note = Some("账号已变更，闪传下载已取消".to_owned());
                return;
            }
            chat.resources.browse.target = Some(FlashTarget {
                owner: pending.owner,
                folder,
            });
            send_query_as(
                ui,
                chat,
                pending.owner,
                Query::FlashUrls {
                    id: pending.id,
                    files: pending.files,
                    prefix: pending.prefix,
                },
            );
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            chat.resources.pending_flash = None;
            chat.resources.browse.note = Some("已取消下载".to_owned());
        }
        Some(_) | None => {}
    }
}

/// 入队前的账号校验：目标账号必须仍是当前账号且仍在线，避免旧文件集落到新账号。
fn flash_guard(chat: &Chat, target: &FlashTarget) -> Result<(), &'static str> {
    if current_owner(chat) != Some(target.owner) {
        return Err("账号已变更，闪传下载已取消");
    }
    if chat.account_uid(target.owner.account).is_none() {
        return Err("账号已离线，闪传下载已取消");
    }
    Ok(())
}

/// 把拿到的下载地址逐个交给文件传输队列，并汇报入队数量。
fn enqueue_flash(ui: &mut Ui<'_>, chat: &mut Chat) {
    let downloads = chat.resources.browse.take_downloads();
    if downloads.is_empty() {
        return;
    }
    let Some(target) = chat.resources.browse.target.clone() else {
        chat.resources.browse.fail("请先选择保存目录");
        return;
    };
    // 回包到入队之间还可能切号或掉线：复核不通过就整批放弃。
    if let Err(reason) = flash_guard(chat, &target) {
        chat.resources.browse.note = Some(reason.to_owned());
        return;
    }
    let folder = target.folder;
    let index = chat.selected;
    let before = chat.transfers.jobs.len();
    for download in &downloads {
        let file = MessageFile {
            file_type: "file".into(),
            url: download.url.clone(),
            size: download.bytes(),
            name: Some(download.file_name()),
            fid: None,
            ..Default::default()
        };
        crate::media::transfers::start_download(
            ui,
            chat,
            index,
            &file,
            Some(folder.clone()),
            false,
        );
    }
    let queued = chat.transfers.jobs.len().saturating_sub(before);
    let failed = downloads.len().saturating_sub(queued);
    if failed == 0 {
        ui.toast(format!("已加入下载队列：{queued} 个文件"))
            .success();
    } else {
        ui.toast(format!("已入队 {queued} 个，{failed} 个未能入队"))
            .warning();
    }
}

/// 查询结果只在窗口打开时轮询；等待期间保持重绘，避免回包沉到下一次输入。
fn poll(ui: &mut Ui<'_>, chat: &mut Chat, actions: &mut Vec<Action>) {
    let browser = &mut chat.resources.browse;
    if let Some(next) = browser.poll() {
        actions.push(Action::Query(next));
    } else if browser.pending() || browser.mutating() {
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
        Action::Flash { files, prefix } => begin_flash(ui, chat, files, prefix),
        Action::FavoriteAdd => {
            if submit_favorite_add(chat) {
                ui.request_repaint_after(Duration::from_millis(120));
            }
        }
        Action::FavoriteDelete => {
            if submit_favorite_delete(chat) {
                ui.request_repaint_after(Duration::from_millis(120));
            }
        }
    }
}

/// 提交新建收藏：本地校验 → 记下发起账号与回执槽 → 发 `favoritesRequest add`。
/// 返回是否已派发；表单错误留在 `form_error` 里由编辑器就地显示，草稿不清空。
fn submit_favorite_add(chat: &mut Chat) -> bool {
    if chat.bridge.is_none() {
        chat.resources.browse.form_error = Some("离线演示不连接 Bridge，无法创建收藏".into());
        return false;
    }
    let request = match chat.resources.browse.draft.request() {
        Ok(request) => request,
        Err(error) => {
            chat.resources.browse.form_error = Some(error.to_owned());
            return false;
        }
    };
    let Some(owner) = current_owner(chat) else {
        chat.resources.browse.form_error = Some("请先打开一个已连接的账号".into());
        return false;
    };
    let (result_tx, rx) = oneshot::channel();
    if let Err(error) = chat.resources.browse.begin_add(owner, rx) {
        chat.resources.browse.form_error = Some(error.to_owned());
        return false;
    }
    if chat
        .dispatch_account(
            owner.account,
            IcaCommand::QueryResource {
                event: "favoritesRequest",
                request,
                result_tx,
            },
        )
        .is_err()
    {
        chat.resources
            .browse
            .reject_mutation("命令通道已关闭，收藏未提交");
        return false;
    }
    true
}

/// 删除当前选中的收藏：先乐观摘除，回执失败时按快照回滚（见 `Browser::poll_mutation`）。
fn submit_favorite_delete(chat: &mut Chat) -> bool {
    if chat.bridge.is_none() {
        chat.resources.browse.error = Some("离线演示不连接 Bridge，无法删除收藏".into());
        return false;
    }
    let Some(cid) = chat.resources.browse.selected.clone() else {
        chat.resources.browse.error = Some("请先选择一条收藏".into());
        return false;
    };
    let Some(owner) = current_owner(chat) else {
        chat.resources.browse.error = Some("请先打开一个已连接的账号".into());
        return false;
    };
    let (result_tx, rx) = oneshot::channel();
    if let Err(error) = chat.resources.browse.begin_delete(owner, &cid, rx) {
        chat.resources.browse.error = Some(error.to_owned());
        return false;
    }
    // 与 Electron 一致：批量删除按数组发送，回执里逐条给出结果码。
    let request = json!({"action": "delete", "cid": [cid]});
    if chat
        .dispatch_account(
            owner.account,
            IcaCommand::QueryResource {
                event: "favoritesRequest",
                request,
                result_tx,
            },
        )
        .is_err()
    {
        chat.resources
            .browse
            .reject_mutation("命令通道已关闭，收藏未提交删除");
        return false;
    }
    true
}

/// 闪传下载第一步：确认在线、拿到文件集 ID，再弹保存目录。
fn begin_flash(ui: &mut Ui<'_>, chat: &mut Chat, files: Vec<Value>, prefix: String) {
    if chat.bridge.is_none() {
        chat.resources
            .browse
            .fail("离线演示不连接 Bridge，无法下载");
        return;
    }
    let Some(id) = chat.resources.browse.fileset.clone() else {
        chat.resources.browse.fail("请先打开闪传目录");
        return;
    };
    if files.is_empty() {
        chat.resources.browse.fail("没有可下载的文件");
        return;
    }
    // 发起时固化账号：之后选目录、申请地址、入队都以它为准。
    let Some(owner) = current_owner(chat) else {
        chat.resources.browse.fail("请先打开一个已连接的账号");
        return;
    };
    let key = chat.resources.browse.next_download_key();
    chat.resources.pending_flash = Some(FlashPending {
        owner,
        key,
        id,
        files,
        prefix,
    });
    ui.show_file_dialog(
        ("flash-download", key),
        FileDialog::open_folder().title("选择闪传保存目录"),
    );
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
    let Some(owner) = current_owner(chat) else {
        chat.resources.browse.fail("请先打开一个已连接的账号");
        return;
    };
    send_query_as(ui, chat, owner, query);
}

/// 按指定账号派发一次只读查询；`owner` 由调用方固化，不随选中账号漂移。
fn send_query_as(ui: &mut Ui<'_>, chat: &mut Chat, owner: Owner, query: Query) {
    if chat.bridge.is_none() {
        chat.resources.browse.fail("离线演示不连接 Bridge");
        return;
    }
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
