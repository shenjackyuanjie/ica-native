//! QQ 验证请求、收藏与闪传。
//!
//! 三扇原生窗口分别显示验证请求、QQ 收藏与 QQ 闪传；验证操作只发给该请求所属账号。
//! 收藏是只读查询、正文只按纯文本显示；闪传下载按用户选的目录复用文件传输队列落盘。
//! 所有下发的动作都在窗口闭包结束后执行，渲染期间不改动对话状态。

pub mod browse;
mod flash_create;
pub mod requests;
mod view;

#[cfg(test)]
mod tests;

use crate::features::resources::browse::{Browser, FlashTarget, Owner, Query};
use crate::features::resources::requests::Requests;
use crate::ica::{BridgeEvent, IcaCommand, types::files::MessageFile};
use crate::media::transfers;
use crate::model::Chat;
use cpui::{FileDialog, FileDialogOutcome, IconName, Key, Ui, Window};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Requests,
    Favorites,
    Flash,
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Requests, Self::Favorites, Self::Flash];

    pub fn window(self) -> Window {
        Window::named(match self {
            Self::Requests => "ica-verification-requests",
            Self::Favorites => "ica-qq-favorites",
            Self::Flash => "ica-qq-flash",
        })
    }

    pub fn for_window(window: Window) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.window() == window)
    }

    pub fn title(self, ui: &Ui<'_>) -> &'static str {
        let tr = crate::app::i18n::text(ui);
        match self {
            Self::Requests => tr.verification_requests,
            Self::Favorites => tr.qq_favorites,
            Self::Flash => tr.qq_flash,
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Requests => IconName::Inbox,
            Self::Favorites => IconName::Bookmark,
            Self::Flash => IconName::FolderOpen,
        }
    }

    fn browser(self, resources: &mut Resources) -> Option<&mut Browser> {
        match self {
            Self::Requests => None,
            Self::Favorites => Some(&mut resources.favorites),
            Self::Flash => Some(&mut resources.browse),
        }
    }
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
    FlashDownloads,
    FlashCreate(flash_create::Action),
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

/// 收藏和闪传使用独立的查询、回执和界面状态；同时打开时互不重置。
#[derive(Default)]
pub struct Resources {
    pub requests: Requests,
    pub favorites: Browser,
    pub browse: Browser,
    pub asking: Option<Asking>,
    pub pending_flash: Option<FlashPending>,
    flash_create: flash_create::State,
    flash_dialog_key: u64,
    flash_share: Option<String>,
}

impl Resources {
    /// 账号断开或注销时撤销其验证请求、收藏/闪传结果与确认框，并取消归它所有的待选目录下载。
    ///
    /// 临时断线时，浏览器只保留身份绑定意图；正在选目录的下载按发起账号作废。
    pub fn reset(&mut self, account: usize, removed: bool) {
        self.flash_create.disconnect(account);
        let dropped = self
            .pending_flash
            .as_ref()
            .is_some_and(|pending| pending.owner.account == account);
        if dropped {
            self.pending_flash = None;
        }
        self.requests.reset(account);
        self.favorites.reset(account, removed);
        if self.browse.reset(account, removed) {
            self.flash_share = None;
        }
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

/// 菜单打开新窗口时尝试读取一次；同一窗口重复唤起不刷新。收藏和闪传独立绑定账号，
/// 主窗切换会话不会改动已打开窗口；再从菜单进入时才改绑。
pub fn open(ui: &mut Ui<'_>, chat: &mut Chat, tool: Tool) {
    let newly_opened = !ui.is_window_open(tool.window());
    let owner = current_owner(chat);
    let waiting = current_account(chat).and_then(|account| disconnected_owner(chat, account));
    let mut rebound = false;
    if tool == Tool::Flash && chat.resources.browse.owner() != owner {
        // 重绑前仍可向原 socket 释放正在上传的任务。
        flash_create::close(chat);
    }
    if let Some(browser) = tool.browser(&mut chat.resources) {
        rebound = browser.owner() != owner;
        if owner.is_some() {
            browser.rebind(owner);
        } else {
            browser.wait_for_reconnect(waiting);
        }
        if tool == Tool::Flash && rebound {
            chat.resources.pending_flash = None;
            chat.resources.flash_share = None;
        }
    }
    open_window(ui, tool);
    match tool {
        Tool::Requests if newly_opened => refresh(ui, chat, true),
        Tool::Favorites if newly_opened || rebound => {
            let favorites = &chat.resources.favorites;
            if chat.bridge.is_some()
                && owner.is_some()
                && !favorites.composing
                && !favorites.confirm_delete
            {
                send_query(ui, chat, Tool::Favorites, Query::Favorites(0));
            }
        }
        _ => {}
    }
}

fn open_window(ui: &mut Ui<'_>, tool: Tool) {
    let (width, height) = match tool {
        Tool::Requests => (640, 680),
        Tool::Favorites => (920, 680),
        Tool::Flash => (810, 660),
    };
    ui.open_window(
        tool.window(),
        crate::app::windows::options(tool.title(ui))
            .size(width, height)
            .min_size(420, 420)
            .locale(ui.locale()),
    );
}

/// 聊天链接仅接管官方 HTTPS 短分享，不接管同域普通网页或相似域名。
pub fn flash_share(url: &reqwest::Url) -> Option<String> {
    if url.scheme() != "https"
        || url.host_str() != Some("qfile.qq.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let path = url.path().strip_prefix("/q/")?;
    let code = path.strip_suffix('/').unwrap_or(path);
    if code.is_empty()
        || code.len() > 128
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    Some(format!("https://qfile.qq.com/q/{code}"))
}

/// 从聊天打开时使用消息所在会话的 Bridge，不借用主窗当前选择。
pub fn open_flash_share(ui: &mut Ui<'_>, chat: &mut Chat, account: usize, input: String) {
    let owner = chat.account_uid(account).map(|uin| Owner { account, uin });
    open_window(ui, Tool::Flash);
    chat.resources.flash_create.visible = false;
    let browser = &chat.resources.browse;
    if owner.is_some()
        && browser.owner() == owner
        && browser.input == input
        && chat.resources.flash_share.as_deref() == Some(input.as_str())
        && (browser.pending() || (browser.fileset.is_some() && browser.error.is_none()))
    {
        return;
    }
    // 新分享顶替旧目录与待选保存位置；已进传输队列的任务不受影响。
    if owner.is_none() || browser.owner() != owner {
        flash_create::close(chat);
    }
    reset_flash_browser(&mut chat.resources);
    let Some(owner) = owner else {
        let waiting = disconnected_owner(chat, account);
        let browser = &mut chat.resources.browse;
        browser.wait_for_reconnect(waiting);
        browser.fail("消息所在的 Bridge 未连接，无法读取此闪传");
        return;
    };
    chat.resources.flash_share = Some(input.clone());
    let browser = &mut chat.resources.browse;
    browser.rebind(Some(owner));
    browser.input = input.clone();
    send_query_as(ui, chat, Tool::Flash, owner, Query::Resolve(input));
}

pub fn close(chat: &mut Chat, tool: Tool) {
    match tool {
        Tool::Requests => chat.resources.asking = None,
        Tool::Favorites => chat.resources.favorites = Browser::default(),
        Tool::Flash => {
            flash_create::close(chat);
            reset_flash_browser(&mut chat.resources);
        }
    }
}

fn reset_flash_browser(resources: &mut Resources) {
    resources.pending_flash = None;
    resources.flash_share = None;
    resources.browse = Browser::default();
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

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, tool: Tool) {
    if tool == Tool::Flash && ui.is_dialog_open(transfers::FLASH_DIALOG) && ui.take_key(Key::Escape)
    {
        ui.close_dialog(transfers::FLASH_DIALOG);
    }
    let accounts = account_labels(chat);
    let mut actions = Vec::new();
    if let Some(browser) = tool.browser(&mut chat.resources) {
        // 重连只重读收藏首页；闪传的旧链接、目录和下载均不重放。
        if browser.resume(|account| chat.bridge.as_ref()?.account_uid(account))
            && tool == Tool::Favorites
        {
            actions.push(Action::Query(Query::Favorites(0)));
        }
        poll(ui, browser, &mut actions);
    }
    if tool == Tool::Flash {
        flash_create::tick(ui, chat);
    }
    view::show(ui, chat, tool, &accounts, &mut actions);
    for action in actions {
        run(ui, chat, tool, action);
    }
    if tool == Tool::Flash {
        // 文件对话框的回执属于发起它的独立窗口。
        flash_folder(ui, chat);
        enqueue_flash(ui, chat);
        let owner = chat
            .resources
            .browse
            .owner()
            .map(|owner| (owner.account, owner.uin));
        transfers::show_flash_downloads(ui, &chat.transfers, owner);
    }
    if ui.take_key(Key::Escape) {
        ui.request_close();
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
            if chat.resources.browse.owner() != Some(pending.owner)
                || chat.account_uid(pending.owner.account) != Some(pending.owner.uin)
            {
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
                Tool::Flash,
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

/// 入队前复核窗口绑定和登录身份，不从当前会话推断下载归属。
fn flash_guard(chat: &Chat, target: &FlashTarget) -> Result<(), &'static str> {
    if chat.resources.browse.owner() != Some(target.owner) {
        return Err("账号已变更，闪传下载已取消");
    }
    if chat.account_uid(target.owner.account) != Some(target.owner.uin) {
        return Err("账号已离线，闪传下载已取消");
    }
    Ok(())
}

/// 把整批文件交给共享队列，持续显示进度和逐项结果，不刷出瞬时通知。
fn enqueue_flash(ui: &mut Ui<'_>, chat: &mut Chat) {
    let downloads = chat.resources.browse.take_downloads();
    if downloads.is_empty() {
        return;
    }
    let Some(target) = chat.resources.browse.target.take() else {
        chat.resources.browse.fail("请先选择保存目录");
        return;
    };
    // 回包到入队之间还可能切号或掉线：复核不通过就整批放弃。
    if let Err(reason) = flash_guard(chat, &target) {
        chat.resources.browse.note = Some(reason.to_owned());
        return;
    }
    let files = downloads.into_iter().map(|download| MessageFile {
        file_type: "file".into(),
        size: download.bytes(),
        name: Some(download.file_name()),
        url: download.url,
        ..Default::default()
    });
    transfers::enqueue_flash_batch(
        &mut chat.transfers,
        target.owner.account,
        target.owner.uin,
        target.folder,
        files,
    );
    ui.waker().wake();
    ui.open_dialog(transfers::FLASH_DIALOG);
}

/// 查询结果只在窗口打开时轮询；等待期间保持重绘，避免回包沉到下一次输入。
fn poll(ui: &mut Ui<'_>, browser: &mut Browser, actions: &mut Vec<Action>) {
    if let Some(next) = browser.poll() {
        actions.push(Action::Query(next));
    } else if browser.pending() || browser.mutating() {
        ui.request_repaint_after(Duration::from_millis(120));
    }
}

fn run(ui: &mut Ui<'_>, chat: &mut Chat, tool: Tool, action: Action) {
    match action {
        Action::Refresh => refresh(ui, chat, false),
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
        Action::Query(query) => {
            if matches!(query, Query::Resolve(_)) {
                chat.resources.flash_share = None;
            }
            send_query(ui, chat, tool, query);
        }
        Action::Flash { files, prefix } => begin_flash(ui, chat, files, prefix),
        Action::FlashDownloads => ui.open_dialog(transfers::FLASH_DIALOG),
        Action::FlashCreate(action) => {
            if let Some(query) = flash_create::run(ui, chat, action) {
                chat.resources.flash_share = None;
                send_query(ui, chat, Tool::Flash, query);
            }
        }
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
        chat.resources.favorites.form_error = Some("离线演示不连接 Bridge，无法创建收藏".into());
        return false;
    }
    let request = match chat.resources.favorites.draft.request() {
        Ok(request) => request,
        Err(error) => {
            chat.resources.favorites.form_error = Some(error.to_owned());
            return false;
        }
    };
    let Some(owner) = chat.resources.favorites.owner() else {
        chat.resources.favorites.form_error = Some("请先打开一个已连接的账号".into());
        return false;
    };
    let (result_tx, rx) = oneshot::channel();
    if let Err(error) = chat.resources.favorites.begin_add(owner, rx) {
        chat.resources.favorites.form_error = Some(error.to_owned());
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
            .favorites
            .reject_mutation("命令通道已关闭，收藏未提交");
        return false;
    }
    true
}

/// 删除当前选中的收藏：先乐观摘除，回执失败时按快照回滚（见 `Browser::poll_mutation`）。
fn submit_favorite_delete(chat: &mut Chat) -> bool {
    if chat.bridge.is_none() {
        chat.resources.favorites.error = Some("离线演示不连接 Bridge，无法删除收藏".into());
        return false;
    }
    let Some(cid) = chat.resources.favorites.selected.clone() else {
        chat.resources.favorites.error = Some("请先选择一条收藏".into());
        return false;
    };
    let Some(owner) = chat.resources.favorites.owner() else {
        chat.resources.favorites.error = Some("请先打开一个已连接的账号".into());
        return false;
    };
    let (result_tx, rx) = oneshot::channel();
    if let Err(error) = chat.resources.favorites.begin_delete(owner, &cid, rx) {
        chat.resources.favorites.error = Some(error.to_owned());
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
            .favorites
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
    let Some(owner) = chat.resources.browse.owner() else {
        chat.resources.browse.fail("请先打开一个已连接的账号");
        return;
    };
    chat.resources.flash_dialog_key += 1;
    let key = chat.resources.flash_dialog_key;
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

/// 只读刷新：逐个已连接账号发 `getSystemMsg`，自动打开时不提示没有可用账号。
fn refresh(ui: &mut Ui<'_>, chat: &mut Chat, automatic: bool) {
    if chat.bridge.is_none() {
        if !automatic {
            ui.toast("离线演示不连接 Bridge").warning();
        }
        return;
    }
    let mut refreshing = false;
    for account in chat.accounts() {
        let Some(_) = chat.account_uid(account) else {
            if !automatic {
                chat.resources.requests.fail(account, "该账号当前未连接");
            }
            continue;
        };
        if chat
            .resources
            .requests
            .inbox(account)
            .is_some_and(|inbox| inbox.loading)
        {
            refreshing = true;
            continue;
        }
        chat.resources.requests.begin(account);
        if chat
            .dispatch_account(account, IcaCommand::GetSystemMsg)
            .is_ok()
        {
            refreshing = true;
        } else {
            chat.resources
                .requests
                .fail(account, "命令通道已关闭，刷新未提交");
        }
    }
    if !automatic && !refreshing {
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

fn send_query(ui: &mut Ui<'_>, chat: &mut Chat, tool: Tool, query: Query) {
    let Some(browser) = tool.browser(&mut chat.resources) else {
        return;
    };
    if tool == Tool::Favorites && (browser.pending() || browser.mutating()) {
        return;
    }
    let Some(owner) = browser.owner() else {
        browser.fail("请先打开一个已连接的账号");
        return;
    };
    send_query_as(ui, chat, tool, owner, query);
}

/// 以窗口绑定的账号派发，不从主窗或其他工具重新读取选中的会话。
fn send_query_as(ui: &mut Ui<'_>, chat: &mut Chat, tool: Tool, owner: Owner, query: Query) {
    if chat.account_uid(owner.account) != Some(owner.uin) {
        if let Some(browser) = tool.browser(&mut chat.resources) {
            browser.fail("账号已断开，查询未提交");
        }
        return;
    }
    let (event, request) = query.request();
    let (result_tx, rx) = oneshot::channel();
    let sent = chat
        .dispatch_account(
            owner.account,
            IcaCommand::QueryResource {
                event,
                request,
                result_tx,
            },
        )
        .is_ok();
    if let Some(browser) = tool.browser(&mut chat.resources) {
        if sent {
            browser.begin(owner, query, rx);
            ui.request_repaint_after(Duration::from_millis(120));
        } else {
            browser.fail("命令通道已关闭，查询未提交");
        }
    }
}

/// 当前选中的账号；没有会话时退回第一个账号。
fn current_account(chat: &Chat) -> Option<usize> {
    chat.rooms
        .get(chat.selected)
        .map(|room| room.account)
        .or_else(|| chat.accounts().into_iter().next())
}

fn current_owner(chat: &Chat) -> Option<Owner> {
    let account = current_account(chat)?;
    Some(Owner {
        account,
        uin: chat.account_uid(account)?,
    })
}

fn disconnected_owner(chat: &Chat, account: usize) -> Option<Owner> {
    let uin = chat.bridge.as_ref()?.disconnected_uid(account)?;
    Some(Owner { account, uin })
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
