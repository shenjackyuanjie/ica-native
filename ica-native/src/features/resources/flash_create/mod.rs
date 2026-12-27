//! 闪传新建页：控制请求经发起窗口绑定的账号，文件字节只发给 QQ。
mod draft;
mod flow;
mod slice;
#[cfg(test)]
mod tests;
pub mod view;

use self::{
    draft::Entry,
    flow::{Completed, Control, Progress},
};
use super::{Query, browse::Owner};
use crate::{
    ica::IcaCommand,
    model::{Chat, Room},
};
use cpui::{FileDialog, FileDialogOutcome, Ui};
use futures_util::FutureExt;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    runtime::{Builder, Runtime},
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Binding {
    owner: Owner,
    generation: u64,
}
impl Binding {
    fn current(chat: &Chat) -> Option<Self> {
        let owner = chat.resources.browse.owner()?;
        let bridge = chat.bridge.as_ref()?;
        (bridge.account_uid(owner.account) == Some(owner.uin)).then(|| Self {
            owner,
            generation: bridge.generation(owner.account),
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Capability {
    #[default]
    Unchecked,
    Checking,
    Ready,
    Unsupported,
    Unavailable,
}

pub enum Action {
    /// 显示或隐藏新建页。
    Show(bool),
    /// 重新探测当前 Bridge 的闪传能力。
    Probe,
    /// 打开文件或目录选择器。
    Pick(bool),
    /// 导入路径输入框中的目录。
    Folder,
    /// 移动当前选中条目。
    Relocate,
    /// 删除当前选中条目。
    Remove,
    /// 开始上传文件集。
    Upload,
    /// 取消当前上传或分享任务。
    Cancel,
    /// 清空结果并新建文件集。
    New,
    /// 返回浏览页的结果。
    BrowseResult,
    /// 将结果发送给指定会话。
    Send(i64),
}

struct Job {
    task_id: Arc<Mutex<Option<String>>>,
    worker: JoinHandle<Result<Completed, &'static str>>,
    control: mpsc::UnboundedReceiver<Control>,
    progress: watch::Receiver<Progress>,
    submitting: bool,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

#[derive(Default)]
pub struct State {
    /// 新建页是否可见。
    pub visible: bool,
    binding: Option<Binding>,
    capability: Capability,
    probe: Option<Reply>,
    name: String,
    entries: Vec<Entry>,
    selected: Option<String>,
    path_input: String,
    recipient_filter: String,
    recipient: Option<i64>,
    picker: Option<u64>,
    import: Option<JoinHandle<Result<Vec<Entry>, &'static str>>>,
    job: Option<Job>,
    result: Option<Completed>,
    share: Option<(Target, Reply)>,
    notice: Option<(&'static str, bool)>,
}

type Reply = oneshot::Receiver<Result<Value, String>>;

impl State {
    /// 返回当前页签标题，按任务阶段显示创建、上传或结果状态。
    pub fn entry_label(&self) -> &'static str {
        if self.result.is_some() {
            "创建结果"
        } else if self.job.is_some() {
            "上传进度"
        } else {
            "新建闪传"
        }
    }

    /// 断开指定账号时清除其任务，并保留可解释的未确认提示。
    pub fn disconnect(&mut self, account: usize) {
        if self.binding.is_some_and(|b| b.owner.account == account) {
            let uncertain =
                self.job.as_ref().is_some_and(|job| job.submitting) || self.share.is_some();
            let text = if uncertain {
                "连接已断开，操作结果未确认；请先核对远端结果，避免重复"
            } else {
                "连接已断开，未完成的闪传已停止，不会在重连后自动重试"
            };
            *self = Self {
                visible: self.visible,
                notice: Some((text, true)),
                ..Self::default()
            };
        }
    }
    fn busy(&self) -> bool {
        self.picker.is_some() || self.import.is_some() || self.job.is_some() || self.share.is_some()
    }
    fn ready(&self) -> bool {
        self.binding.is_some() && self.capability == Capability::Ready && !self.busy()
    }
}

#[derive(Clone, Copy)]
struct Target {
    id: i64,
    group: bool,
}
impl Target {
    fn for_room(room: &Room) -> Option<Self> {
        let id = room.remote_id.checked_abs()?;
        // Bridge 把数字接收方转换为 JS Number，只允许安全整数。
        (id > 0 && id <= 9_007_199_254_740_991).then_some(Self {
            id,
            group: room.group,
        })
    }
    fn confirmed(self, response: &Value) -> bool {
        let Some([status]) = response.as_array().map(Vec::as_slice) else {
            return false;
        };
        let peer = &status["target"];
        status["result"].as_i64() == Some(0)
            && if self.group {
                peer["type"].as_str() == Some("group")
                    && peer["target"].as_str().and_then(|s| s.parse().ok()) == Some(self.id)
            } else {
                // QQ 将好友号码映射为 UID；Bridge 已核对 UID 与实际请求目标一致。
                peer["type"].as_str() == Some("private")
                    && peer["target"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("u_") && id.len() > 2)
            }
    }
}

/// 返回上传协议使用的当前 Unix 秒时间戳。
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
/// 校验 Bridge 返回的文件集/任务 ID，只接受有限长度的 ASCII 安全字符。
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn runtime() -> Option<&'static Runtime> {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("ica-flash-upload")
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
}

fn command(
    chat: &Chat,
    binding: Binding,
    request: Value,
    result_tx: oneshot::Sender<Result<Value, String>>,
) -> bool {
    Binding::current(chat) == Some(binding)
        && chat
            .dispatch_account(
                binding.owner.account,
                IcaCommand::QueryResource {
                    event: "flashTransferRequest",
                    request,
                    result_tx,
                },
            )
            .is_ok()
}
fn query(chat: &Chat, binding: Binding, request: Value) -> Option<Reply> {
    let (tx, rx) = oneshot::channel();
    command(chat, binding, request, tx).then_some(rx)
}
fn release(chat: &Chat, binding: Binding, task_id: Option<String>) {
    let (Some(task_id), Some(runtime)) = (task_id, runtime()) else {
        return;
    };
    if let Some(reply) = query(
        chat,
        binding,
        json!({"action":"release_upload", "task_id":task_id}),
    ) {
        // release 回收当前 socket 的任务凭证，不会删除远端文件集。
        runtime.spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(125), reply).await;
        });
    }
}
fn cancel_job(chat: &mut Chat, forced: bool) -> bool {
    let state = &mut chat.resources.flash_create;
    let Some(job) = state.job.as_ref() else {
        return false;
    };
    if job.submitting && !forced {
        return false;
    }
    let binding = state.binding;
    let job = state.job.take().expect("已检查上传任务");
    let submitting = job.submitting;
    let id = job.task_id.lock().expect("上传任务标识锁").clone();
    drop(job);
    if let Some(binding) = binding
        && !submitting
    {
        release(chat, binding, id);
    }
    true
}
pub fn close(chat: &mut Chat) {
    cancel_job(chat, true);
    chat.resources.flash_create = State::default();
}

fn probe(chat: &mut Chat) {
    let Some(binding) = Binding::current(chat) else {
        return;
    };
    let pending = query(chat, binding, json!({"action":"capabilities"}));
    let state = &mut chat.resources.flash_create;
    state.capability = if pending.is_some() {
        Capability::Checking
    } else {
        Capability::Unavailable
    };
    state.probe = pending;
}
fn capability(response: Result<Value, String>, owner: Owner) -> Capability {
    let data = match response {
        Ok(data) => data,
        Err(error) if error.contains("不支持 QQ 闪传") => return Capability::Unsupported,
        Err(_) => return Capability::Unavailable,
    };
    if data["available"].as_bool() != Some(true)
        || data["client_upload_version"].as_u64() != Some(2)
    {
        return Capability::Unsupported;
    }
    if !data["uin"].is_null()
        && data["uin"]
            .as_i64()
            .or_else(|| data["uin"].as_str()?.parse().ok())
            != Some(owner.uin)
    {
        return Capability::Unavailable;
    }
    Capability::Ready
}
fn take_reply(slot: &mut Reply) -> Option<Result<Value, String>> {
    match slot.try_recv() {
        Ok(reply) => Some(reply),
        Err(oneshot::error::TryRecvError::Closed) => Some(Err(String::new())),
        Err(oneshot::error::TryRecvError::Empty) => None,
    }
}

pub fn tick(ui: &mut Ui<'_>, chat: &mut Chat) {
    let current = Binding::current(chat);
    let state = &mut chat.resources.flash_create;
    if state.binding != current {
        if let Some(binding) = state.binding {
            state.disconnect(binding.owner.account);
        }
        state.binding = current;
    }
    let Some(binding) = current else {
        return;
    };
    if state.visible && state.capability == Capability::Unchecked {
        probe(chat);
    }
    let state = &mut chat.resources.flash_create;
    if let Some(response) = state.probe.as_mut().and_then(take_reply) {
        state.probe = None;
        state.capability = capability(response, binding.owner);
    }
    if let Some(key) = state.picker {
        match ui.file_dialog_outcome(("flash-add", key)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                state.picker = None;
                if !paths.is_empty() {
                    start_import(state, paths.to_vec());
                }
            }
            Some(FileDialogOutcome::Cancelled) => {
                state.picker = None;
                state.notice = Some(("已取消选择，清单未改变", false));
            }
            Some(FileDialogOutcome::Unavailable) => {
                state.picker = None;
                state.notice = Some(("系统文件选择器不可用", true));
            }
            _ => {}
        }
    }
    poll_jobs(chat, binding);
    let state = &chat.resources.flash_create;
    if state.probe.is_some() || state.busy() {
        ui.request_repaint_after(Duration::from_millis(60));
    }
}

fn start_import(state: &mut State, paths: Vec<PathBuf>) {
    let Some(runtime) = runtime() else {
        state.notice = Some(("无法启动文件导入", true));
        return;
    };
    let existing = state.entries.clone();
    state.import = Some(runtime.spawn_blocking(move || draft::import(paths, &existing)));
}

fn poll_jobs(chat: &mut Chat, binding: Binding) {
    let state = &mut chat.resources.flash_create;
    if let Some(outcome) = state.import.as_mut().and_then(|job| job.now_or_never()) {
        state.import = None;
        state.notice = match outcome
            .unwrap_or(Err("导入已中止"))
            .and_then(|entries| draft::extend(&mut state.entries, entries))
        {
            Ok(()) => None,
            Err(error) => Some((error, true)),
        };
    }
    if let Some((target, response)) = state
        .share
        .as_mut()
        .and_then(|(target, reply)| Some((*target, take_reply(reply)?)))
    {
        state.share = None;
        state.notice = Some(
            if response.as_ref().is_ok_and(|data| target.confirmed(data)) {
                state.recipient = None;
                ("已确认发送闪传卡片", false)
            } else {
                ("未确认分享成功；请先检查目标聊天，避免重复发送", true)
            },
        );
    }
    if let Some(outcome) = state
        .job
        .as_mut()
        .and_then(|job| (&mut job.worker).now_or_never())
    {
        let job = state.job.take().expect("已检查上传任务");
        let id = job.task_id.lock().expect("上传任务标识锁").clone();
        match outcome.unwrap_or(Err("上传未完成，若已发出提交请先核对远端结果"))
        {
            Ok(result) => {
                state.result = Some(result);
                state.notice = None;
            }
            Err(error) => {
                state.notice = Some((error, true));
                release(chat, binding, id);
            }
        }
        return;
    }
    let Some(job) = state.job.as_mut() else {
        return;
    };
    if let Ok(Control { request, reply }) = job.control.try_recv() {
        job.submitting = request["action"] == "submit";
        // 派发失败时关闭回执，工作线程不会推进下一步。
        command(chat, binding, request, reply);
    }
}

fn start_upload(state: &mut State) {
    let Some(runtime) = runtime() else {
        state.notice = Some(("无法启动文件上传", true));
        return;
    };
    let uploader = match slice::Uploader::new() {
        Ok(uploader) => uploader,
        Err(error) => {
            state.notice = Some((error, true));
            return;
        }
    };
    launch(state, runtime, uploader);
}

fn launch(state: &mut State, runtime: &Runtime, uploader: slice::Uploader) {
    let (tx, control) = mpsc::unbounded_channel();
    let (steps, progress) = watch::channel(Progress::Hash(0, 0));
    let task_id = Arc::new(Mutex::new(None));
    let worker = runtime.spawn(flow::upload(
        state.entries.clone(),
        state.name.clone(),
        tx,
        steps,
        Arc::clone(&task_id),
        uploader,
    ));
    state.notice = None;
    state.job = Some(Job {
        task_id,
        worker,
        control,
        progress,
        submitting: false,
    });
}

fn start_share(chat: &mut Chat, room_id: i64) {
    let Some(binding) = Binding::current(chat) else {
        return;
    };
    let Some(bridge) = &chat.bridge else {
        return;
    };
    let state = &chat.resources.flash_create;
    let Some(result) = &state.result else {
        return;
    };
    if !state.ready() || state.recipient != Some(room_id) {
        return;
    }
    if result.expiry.is_some_and(|time| time <= now()) {
        chat.resources.flash_create.notice = Some(("文件集已过期，不能分享", true));
        return;
    }
    let target = chat
        .rooms
        .iter()
        .find(|room| {
            !room.hidden
                && room.id == room_id
                && room.account == binding.owner.account
                && bridge.owns_room(room.account, room.id, room.remote_id)
        })
        .and_then(Target::for_room);
    let Some(target) = target else {
        chat.resources.flash_create.notice = Some(("接收方不属于当前闪传账号或已不可用", true));
        return;
    };
    let request =
        json!({"action":"send", "fileset_id":result.id, "target":target.id, "group":target.group});
    let reply = query(chat, binding, request);
    let state = &mut chat.resources.flash_create;
    state.notice = reply
        .is_none()
        .then_some(("命令通道已关闭，分享未提交", true));
    state.share = reply.map(|reply| (target, reply));
}

pub fn run(ui: &mut Ui<'_>, chat: &mut Chat, action: Action) -> Option<Query> {
    let current = Binding::current(chat);
    let state = &mut chat.resources.flash_create;
    match action {
        Action::Show(show) => state.visible = show,
        Action::Probe if current.is_some() && !state.busy() && state.probe.is_none() => probe(chat),
        Action::Cancel => {
            if cancel_job(chat, false) {
                chat.resources.flash_create.notice =
                    Some(("已停止上传；远端可能保留未提交的文件集，不能续传", false));
            }
        }
        Action::BrowseResult => {
            let result = state.result.as_ref()?;
            if current == state.binding
                && current.is_some()
                && result.expiry.is_none_or(|time| time > now())
                && !chat.resources.browse.pending()
                && chat.resources.pending_flash.is_none()
            {
                let id = result.id.clone();
                chat.resources.browse.input = result.link.clone().unwrap_or_else(|| id.clone());
                state.visible = false;
                return Some(Query::Directory {
                    id,
                    folders: Vec::new(),
                });
            }
        }
        Action::New if !state.busy() && state.result.is_some() => {
            state.entries.clear();
            state.name.clear();
            state.result = None;
            state.selected = None;
            state.path_input.clear();
            state.recipient = None;
            state.recipient_filter.clear();
            state.notice = None;
        }
        _ if current.is_none() || current != state.binding || !state.ready() => {}
        Action::Send(room) => start_share(chat, room),
        Action::Pick(directory) if state.result.is_none() => {
            chat.resources.flash_dialog_key += 1;
            let key = chat.resources.flash_dialog_key;
            state.picker = Some(key);
            state.notice = None;
            let dialog = if directory {
                FileDialog::open_folder().title("导入闪传目录")
            } else {
                FileDialog::open_files().title("添加闪传文件")
            };
            ui.show_file_dialog(("flash-add", key), dialog);
        }
        Action::Folder | Action::Relocate if state.result.is_none() => {
            let path = state.path_input.trim().to_owned();
            let result = if matches!(action, Action::Folder) {
                draft::extend(
                    &mut state.entries,
                    vec![Entry {
                        relative: path.clone(),
                        source: None,
                        size: 0,
                    }],
                )
            } else if let Some(from) = &state.selected {
                draft::relocate(&mut state.entries, from, &path)
            } else {
                Err("请先选择要整理的项目")
            };
            state.notice = match result {
                Ok(()) => {
                    state.selected = Some(path);
                    None
                }
                Err(error) => Some((error, true)),
            };
        }
        Action::Remove if state.result.is_none() => {
            if let Some(path) = state.selected.take() {
                draft::remove(&mut state.entries, &path);
                state.path_input.clear();
                state.notice = None;
            }
        }
        Action::Upload
            if state.result.is_none() && state.entries.iter().any(|e| !e.directory()) =>
        {
            start_upload(state);
        }
        _ => {}
    }
    ui.request_repaint();
    None
}
