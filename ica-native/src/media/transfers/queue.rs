//! 下载队列：启动任务、线程回执与 Bridge 事件。

use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicU64, mpsc};

use cpui::{Ui, Waker};
use serde_json::{Value, json};

use crate::directory::Key;
use crate::ica::{BridgeEvent, IcaCommand, types::files::MessageFile};
use crate::media::transfers::{
    FlashBatch, JobStatus, PendingResolve, ResolveTarget, Result, TransferJob, Transfers,
    VideoPreview, default_download_dir, rules::ensure_rules_loaded, storage,
};
use crate::model::Chat;

pub fn start_download(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    file: &MessageFile,
    folder: Option<PathBuf>,
    open_after: bool,
) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let account = room.account;
    let is_group = room.group;
    let explicit_folder = folder.is_some();
    let target_dir = destination(chat, index, folder);
    let file_name = download_name(file);

    if let Some(bytes) = crate::app::demo::bundled_demo_file(chat.mode(), file) {
        if !explicit_folder {
            ui.toast("请使用另存为并选择本地目录").warning();
            return;
        }
        chat.transfers.next_id += 1;
        let job_id = chat.transfers.next_id;
        save_local(ui, chat, job_id, account, file_name, target_dir, bytes);
        return;
    }

    if !file.url.trim().is_empty() {
        start_resolved(ui, chat, account, file, target_dir, open_after);
        return;
    }

    chat.transfers.next_id += 1;
    let job_id = chat.transfers.next_id;
    let expected = file.size.filter(|&n| n > 0).map(|n| n as u64);

    let Some(fid) = file.fid.as_deref().filter(|s| !s.is_empty()) else {
        ui.toast("该附件缺少下载地址或文件 ID").warning();
        return;
    };
    if chat.bridge.is_none() {
        ui.toast("离线演示附件没有远端地址").warning();
        return;
    }

    chat.transfers.jobs.insert(
        0,
        TransferJob {
            id: job_id,
            account,
            flash_batch: None,
            file_name: file_name.clone(),
            url: None,
            folder: target_dir,
            saved_name: None,
            expected_size: expected,
            progress: Arc::new(AtomicU64::new(0)),
            status: JobStatus::ResolvingUrl,
            error: None,
            open_after,
            rx: None,
        },
    );
    // 下载入口同样按会话定位连接：账号离线时直接失败，不会退回到别的账号。
    let key = Key::of(room);
    let request = PendingResolve {
        job_id,
        key,
        fid: fid.to_owned(),
        group: is_group,
    };
    ui.toast(resolve_download(chat, request));
}

pub fn destination(chat: &Chat, index: usize, folder: Option<PathBuf>) -> PathBuf {
    folder.unwrap_or_else(|| {
        chat.rooms[index]
            .download_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(|| default_download_dir(chat), PathBuf::from)
    })
}

pub fn save_quoted_image(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    file: &MessageFile,
    folder: PathBuf,
    bytes: &[u8],
) {
    chat.transfers.next_id += 1;
    let job = chat.transfers.next_id;
    let account = chat.rooms[index].account;
    save_local(ui, chat, job, account, download_name(file), folder, bytes);
}

/// 已解析的下载地址可以直接入队，不借用当前会话来推断归属。
fn start_resolved(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    account: usize,
    file: &MessageFile,
    folder: PathBuf,
    open_after: bool,
) {
    let mut job = resolved_job(&mut chat.transfers, account, file, folder, open_after);
    spawn_download(&mut job, ui.waker());
    ui.toast(format!("开始下载：{}", job.file_name));
    chat.transfers.jobs.insert(0, job);
}

/// 闪传走同一个下载线程和任务列表，只关闭逐项 toast，并保留没有地址的失败项。
pub fn enqueue_flash_batch(
    transfers: &mut Transfers,
    account: usize,
    uin: i64,
    folder: PathBuf,
    files: impl IntoIterator<Item = MessageFile>,
) {
    let batch = FlashBatch {
        id: transfers.next_id + 1,
        uin,
    };
    let jobs: Vec<_> = files
        .into_iter()
        .map(|file| {
            let mut job = resolved_job(transfers, account, &file, folder.clone(), false);
            job.flash_batch = Some(batch);
            if file.url.trim().is_empty() {
                job.url = None;
                job.status = JobStatus::Failed;
                job.error = Some("没有可用下载地址".into());
            } else {
                job.status = JobStatus::Queued;
            }
            job
        })
        .collect();
    transfers.jobs.splice(..0, jobs);
}

/// 闪传大量文件共用少量下载槽；按入队顺序派发，不依赖闪传窗口存活。
pub fn pump_flash(transfers: &mut Transfers, waker: &Waker) {
    const PARALLEL_DOWNLOADS: usize = 4;
    let active = transfers
        .jobs
        .iter()
        .filter(|job| job.flash_batch.is_some() && job.status == JobStatus::Downloading)
        .count();
    let mut slots = PARALLEL_DOWNLOADS.saturating_sub(active);
    while slots > 0 {
        let Some(job) = transfers
            .jobs
            .iter_mut()
            .filter(|job| job.flash_batch.is_some() && job.status == JobStatus::Queued)
            .min_by_key(|job| job.id)
        else {
            break;
        };
        job.status = JobStatus::Downloading;
        if !cfg!(test) {
            // 离屏回归由内存回执推进同一条队列，不执行真实下载。
            spawn_download(job, waker.clone());
        }
        slots -= usize::from(job.status == JobStatus::Downloading);
    }
}

fn resolved_job(
    transfers: &mut Transfers,
    account: usize,
    file: &MessageFile,
    folder: PathBuf,
    open_after: bool,
) -> TransferJob {
    transfers.next_id += 1;
    TransferJob {
        id: transfers.next_id,
        account,
        flash_batch: None,
        file_name: download_name(file),
        url: Some(file.url.clone()),
        folder,
        saved_name: None,
        expected_size: file.size.filter(|&n| n > 0).map(|n| n as u64),
        progress: Arc::new(AtomicU64::new(0)),
        status: JobStatus::Downloading,
        error: None,
        open_after,
        rx: None,
    }
}

fn download_name(file: &MessageFile) -> String {
    file.name
        .clone()
        .filter(|s| storage::safe_name(s))
        .unwrap_or_else(|| "ica-download.bin".into())
}

/// 保存已有的原始字节，不经过网络、URL 解析或外部打开。
fn save_local(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    job_id: u64,
    account: usize,
    file_name: String,
    folder: PathBuf,
    bytes: &[u8],
) {
    let total = bytes.len() as u64;
    let (status, saved_name, error) = match storage::save(&folder, &file_name, bytes) {
        Ok(saved_name) => {
            tracing::info!(job_id, account, bytes = total, "本地附件已保存");
            (JobStatus::Done, Some(saved_name), None)
        }
        Err(error) => {
            tracing::warn!(job_id, account, error, "本地附件保存失败");
            (JobStatus::Failed, None, Some(error))
        }
    };
    let progress = if status == JobStatus::Done { total } else { 0 };
    chat.transfers.jobs.insert(
        0,
        TransferJob {
            id: job_id,
            account,
            flash_batch: None,
            file_name,
            url: None,
            folder,
            saved_name: saved_name.clone(),
            expected_size: Some(total),
            progress: Arc::new(AtomicU64::new(progress)),
            status,
            error: error.map(str::to_owned),
            open_after: false,
            rx: None,
        },
    );
    if let Some(saved_name) = saved_name {
        ui.toast(format!("已保存：{saved_name}")).success();
    } else if let Some(error) = error {
        ui.toast(error).warning();
    }
}

/// 排一次地址解析并返回给用户的一句话；同一账号同一目标串行，前面的回包到了才派发下一个。
pub fn resolve_download(chat: &mut Chat, request: PendingResolve) -> String {
    let lane = request.lane();
    let name = chat
        .transfers
        .jobs
        .iter()
        .find(|job| job.id == request.job_id)
        .map_or_else(|| "附件".to_owned(), |job| job.file_name.clone());
    let queue = chat.transfers.resolving.entry(lane).or_default();
    queue.push(request);
    if queue.len() > 1 {
        return format!("正在排队获取下载地址：{name}");
    }
    match pump(chat, lane) {
        Ok(()) => format!("正在获取下载地址：{name}"),
        Err(error) => error,
    }
}

/// 派发队首请求；失败时整条队列一起落到 Failed，后面的任务不会无限等下去。
fn pump(chat: &mut Chat, lane: (usize, ResolveTarget)) -> std::result::Result<(), String> {
    let request = chat
        .transfers
        .resolving
        .get(&lane)
        .and_then(|queue| queue.first().cloned());
    let Some(request) = request else {
        chat.transfers.resolving.remove(&lane);
        return Ok(());
    };
    match dispatch(chat, &request) {
        Ok(()) => Ok(()),
        Err(error) => {
            fail(chat, lane, &error);
            Err(error)
        }
    }
}

/// 按会话定位派发一次地址解析；账号离线或会话消失时返回可读原因，绝不回退到别的连接。
fn dispatch(chat: &mut Chat, request: &PendingResolve) -> std::result::Result<(), String> {
    let Some(index) = request.key.index(chat) else {
        return Err("会话已失效，下载地址未请求".into());
    };
    let fid = request.fid.clone();
    if request.group {
        chat.dispatch(index, move |remote_id| IcaCommand::FileManagerCall {
            gin: remote_id.abs(),
            event: "download".into(),
            args: vec![json!(fid)],
            expect_ack: true,
        })
        .map_err(|error| format!("群文件下载地址未请求：{error}"))
    } else {
        chat.dispatch(index, move |_| IcaCommand::SocketApiCall {
            event: "getPrivateFileUrl".into(),
            args: vec![json!(fid)],
            expect_ack: true,
        })
        .map_err(|error| format!("私聊文件下载地址未请求：{error}"))
    }
}

fn fail(chat: &mut Chat, lane: (usize, ResolveTarget), reason: &str) {
    let Some(queue) = chat.transfers.resolving.remove(&lane) else {
        return;
    };
    tracing::warn!(
        account = lane.0,
        jobs = queue.len(),
        reason = %reason,
        "解析文件下载地址失败"
    );
    for request in queue {
        if let Some(job) = chat
            .transfers
            .jobs
            .iter_mut()
            .find(|job| job.id == request.job_id)
        {
            job.status = JobStatus::Failed;
            job.error = Some(reason.to_owned());
        }
    }
}

/// 收到回包：按 FIFO 结算队首，再派发下一个；回包不带文件 ID，顺序就是唯一的对应关系。
fn settle(chat: &mut Chat, lane: (usize, ResolveTarget), url: Option<String>, reason: &str) {
    let request = chat
        .transfers
        .resolving
        .get_mut(&lane)
        .and_then(|queue| (!queue.is_empty()).then(|| queue.remove(0)));
    let Some(request) = request else {
        return;
    };
    if let Some(job) = chat
        .transfers
        .jobs
        .iter_mut()
        .find(|job| job.id == request.job_id)
    {
        if let Some(url) = url {
            job.url = Some(url);
            job.status = JobStatus::Downloading;
            spawn_download_silent(job);
        } else {
            tracing::warn!(
                job_id = job.id,
                account = job.account,
                reason = %reason,
                "解析文件下载地址失败"
            );
            job.status = JobStatus::Failed;
            job.error = Some(reason.to_owned());
        }
    }
    if chat
        .transfers
        .resolving
        .get(&lane)
        .is_some_and(Vec::is_empty)
    {
        chat.transfers.resolving.remove(&lane);
    } else {
        let _ = pump(chat, lane);
    }
}

fn spawn_download(job: &mut TransferJob, waker: Waker) {
    let Some(url) = job.url.clone() else {
        return;
    };
    let job_id = job.id;
    let account = job.account;
    let folder = job.folder.clone();
    let name = job.file_name.clone();
    let expected = job.expected_size;
    let progress = job.progress.clone();
    let (tx, rx) = mpsc::channel();
    job.rx = Some(rx);
    let spawned = std::thread::Builder::new()
        .name("ica-native-download".into())
        .spawn(move || {
            let res = (|| -> Result<String> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "无法启动下载运行时")?;
                let bytes = rt.block_on(storage::fetch(&url, expected, &progress))?;
                std::fs::create_dir_all(&folder).map_err(|_| "无法创建下载目录")?;
                storage::save(&folder, &name, &bytes)
            })();
            match &res {
                Ok(_) => tracing::info!(job_id, account, "文件下载任务完成"),
                Err(error) => tracing::warn!(job_id, account, error = %error, "文件下载任务失败"),
            }
            let _ = tx.send(res);
            waker.wake();
        });
    if let Err(error) = spawned {
        tracing::error!(job_id, account, error = %error, "无法启动下载线程");
        job.status = JobStatus::Failed;
        job.error = Some("无法启动下载线程".into());
        job.rx = None;
    }
}

fn spawn_download_silent(job: &mut TransferJob) {
    // 回归用例只验证入队和归属，不启动真实网络或磁盘任务。
    if cfg!(test) {
        return;
    }
    let Some(url) = job.url.clone() else {
        return;
    };
    let job_id = job.id;
    let account = job.account;
    let folder = job.folder.clone();
    let name = job.file_name.clone();
    let expected = job.expected_size;
    let progress = job.progress.clone();
    let (tx, rx) = mpsc::channel();
    job.rx = Some(rx);
    let spawned = std::thread::Builder::new()
        .name("ica-native-autodl".into())
        .spawn(move || {
            let res = (|| -> Result<String> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "无法启动下载运行时")?;
                let bytes = rt.block_on(storage::fetch(&url, expected, &progress))?;
                std::fs::create_dir_all(&folder).map_err(|_| "无法创建下载目录")?;
                storage::save(&folder, &name, &bytes)
            })();
            match &res {
                Ok(_) => tracing::info!(job_id, account, "自动下载任务完成"),
                Err(error) => tracing::warn!(job_id, account, error = %error, "自动下载任务失败"),
            }
            let _ = tx.send(res);
        });
    if let Err(error) = spawned {
        tracing::error!(job_id, account, error = %error, "无法启动自动下载线程");
    }
}

pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    ensure_rules_loaded(&mut chat.transfers);
    // 回包要按账号落到自己的队列：事件里的 bridge_key 就是账号序号。
    let account = event.bridge_key.parse::<usize>().ok();
    let name = event.name();
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);

    if name == "addMessage" {
        let Some(account) = account.filter(|&owner| chat.account_uid(owner) == Some(uin)) else {
            return;
        };
        let Some(id) = crate::ica::types::message::message_id(&data["message"]["_id"]) else {
            return;
        };
        if let Some(remote_id) = data["roomId"].as_i64()
            && let Some(room) = chat
                .rooms
                .iter()
                .find(|room| room.account == account && room.remote_id == remote_id)
            && let Some(message) = room
                .messages
                .iter()
                .find(|m| m.remote_id == id && !m.system && !m.hidden)
            && chat
                .bridge
                .as_ref()
                .is_some_and(|b| !b.redacted(account, remote_id, &id))
        {
            let rule = chat.transfers.rules.get(&(room.account, room.remote_id));
            let enabled = room
                .auto_download
                .or_else(|| rule.map(|r| r.auto_download))
                .unwrap_or(false);
            if enabled {
                let folder = room
                    .download_path
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        rule.map(|r| r.path.as_str())
                            .filter(|s| !s.trim().is_empty())
                    })
                    .map_or_else(|| default_download_dir(chat), PathBuf::from);
                for mf in &message.downloads {
                    if storage::validate(&mf.url).is_ok() {
                        chat.transfers.next_id += 1;
                        let mut job = TransferJob {
                            id: chat.transfers.next_id,
                            account: room.account,
                            flash_batch: None,
                            file_name: mf
                                .name
                                .clone()
                                .filter(|s| storage::safe_name(s))
                                .unwrap_or_else(|| "auto-file.bin".into()),
                            url: Some(mf.url.clone()),
                            folder: folder.clone(),
                            saved_name: None,
                            expected_size: mf.size.filter(|&n| n > 0).map(|n| n as u64),
                            progress: Arc::new(AtomicU64::new(0)),
                            status: JobStatus::Downloading,
                            error: None,
                            open_after: false,
                            rx: None,
                        };
                        spawn_download_silent(&mut job);
                        chat.transfers.jobs.insert(0, job);
                    }
                }
            }
        }
        return;
    }

    match name {
        // 回包只带 gin（私聊连 gin 都没有），按账号 + 目标找到对应队列，再按 FIFO 结算队首。
        "fileManagerResponse" if data["event"].as_str() == Some("download") => {
            if let Some(account) = account {
                let gin = data["gin"].as_i64().unwrap_or_default();
                settle(
                    chat,
                    (account, ResolveTarget::Group(gin)),
                    extract_url(&data["ack"]),
                    "无法获取群文件下载链接",
                );
            }
        }
        "socketApiResponse" if data["event"].as_str() == Some("getPrivateFileUrl") => {
            if let Some(account) = account {
                settle(
                    chat,
                    (account, ResolveTarget::Private),
                    extract_url(&data["ack"]),
                    "无法获取私聊文件下载链接",
                );
            }
        }
        // 取地址失败时 Bridge 会用 commandFailed 报错；不消费它，任务会一直停在“解析中”。
        "commandFailed" => {
            let reason = data["message"]
                .as_str()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .unwrap_or("下载地址获取失败");
            if let Some(account) = account {
                match data["kind"].as_str() {
                    Some("fileManagerCall") => {
                        let gin = data["gin"].as_i64().unwrap_or_default();
                        settle(chat, (account, ResolveTarget::Group(gin)), None, reason);
                    }
                    Some("socketApiCall")
                        if data["event"].as_str() == Some("getPrivateFileUrl") =>
                    {
                        settle(chat, (account, ResolveTarget::Private), None, reason);
                    }
                    Some("socketApiCall") if data["event"].as_str() == Some("getMsgNewURL") => {
                        let matched = chat.transfers.video.as_ref().is_some_and(|video| {
                            video_refresh_matches(chat, data, Some(account), video)
                        });
                        if matched {
                            let request_id = chat
                                .transfers
                                .video
                                .as_ref()
                                .and_then(|video| video.refresh_request)
                                .unwrap_or_default();
                            if let Some(video) = chat.transfers.video.as_mut() {
                                video.refresh_request = None;
                            }
                            // Bridge 返回的原始错误文本只给状态行，日志不带响应原文。
                            tracing::warn!(
                                account,
                                request_id,
                                reply = "commandFailed",
                                "刷新视频地址失败：Bridge 返回命令失败"
                            );
                            chat.status = format!("刷新视频地址失败：{reason}");
                        } else {
                            tracing::debug!(
                                account,
                                reply = "commandFailed",
                                response_request_id = ?data["requestId"].as_u64(),
                                "视频地址刷新失败回执未匹配当前预览，已忽略"
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
        "socketApiResponse" if data["event"].as_str() == Some("getMsgNewURL") => {
            let matched = chat
                .transfers
                .video
                .as_ref()
                .is_some_and(|video| video_refresh_matches(chat, data, account, video));
            if !matched {
                tracing::debug!(
                    account = ?account,
                    reply = "socketApiResponse",
                    response_request_id = ?data["requestId"].as_u64(),
                    "视频地址刷新回包未匹配当前预览，已忽略"
                );
                return;
            }
            let Some(target) = chat.transfers.video.as_ref() else {
                return;
            };
            let account = target.account;
            let request_id = target.refresh_request.unwrap_or_default();
            let room_id = target.room_id;
            let remote_room = target.remote_room;
            let remote_msg_id = target.remote_msg_id.clone();
            let previous = target.file.clone();
            let url = extract_url(&data["ack"]).filter(|url| url != "error");
            if let Some(video) = chat.transfers.video.as_mut() {
                video.refresh_request = None;
                if let Some(url) = &url {
                    video.file.url.clone_from(url);
                }
            }
            if let Some(url) = url {
                if let Some(room) = chat.rooms.iter_mut().find(|room| {
                    room.account == account && room.id == room_id && room.remote_id == remote_room
                }) && let Some(message) = room
                    .messages
                    .iter_mut()
                    .find(|message| !message.system && message.remote_id == remote_msg_id)
                {
                    for file in &mut message.downloads {
                        if same_video_file(file, &previous) {
                            file.url.clone_from(&url);
                        }
                    }
                }
                tracing::info!(
                    account,
                    request_id,
                    reply = "socketApiResponse",
                    "视频地址刷新成功"
                );
                chat.status = "已刷新视频地址".into();
            } else {
                tracing::warn!(
                    account,
                    request_id,
                    reply = "socketApiResponse",
                    "视频地址刷新未返回有效地址"
                );
                chat.status = "刷新视频地址失败：未获取到有效地址".into();
            }
        }
        _ => {}
    }
}

/// 统一解析后的 renewMessage 补丁：只在视频预览目标仍匹配时更新其附件。
pub fn on_renewal(chat: &mut Chat, renewal: &crate::bridge::patch::Renewal) {
    apply_renewal_video(
        chat,
        Some(renewal.account),
        renewal.room_id,
        &renewal.message_id,
        renewal.patch.files.as_deref(),
    );
}

fn apply_renewal_video(
    chat: &mut Chat,
    account: Option<usize>,
    room_id: Option<i64>,
    message_id: &str,
    files: Option<&[MessageFile]>,
) {
    let Some(account) = account else {
        return;
    };
    let matched = chat.transfers.video.as_ref().is_some_and(|video| {
        video.account == account
            && video.remote_msg_id == message_id
            && room_id == Some(video.remote_room)
    });
    if !matched {
        return;
    }
    if let Some(files) = files
        && let Some(video) = chat.transfers.video.as_mut()
    {
        if let Some(file) = files.iter().find(|file| same_video_file(file, &video.file)) {
            video.file = file.clone();
        } else {
            chat.transfers.video = None;
        }
    }
}

/// 刷新回执必须对应打开预览时的账号、房间与消息，并匹配在途请求号或代际。
fn video_refresh_matches(
    chat: &Chat,
    data: &Value,
    account: Option<usize>,
    video: &VideoPreview,
) -> bool {
    if account != Some(video.account) || video.refresh_request.is_none() {
        return false;
    }
    if let Some(request_id) = data["requestId"].as_u64() {
        if video.refresh_request != Some(request_id) {
            return false;
        }
    } else {
        let generation = chat
            .bridge
            .as_ref()
            .map_or(0, |bridge| bridge.generation(video.account));
        if generation != video.refresh_generation {
            return false;
        }
    }
    chat.rooms.iter().any(|room| {
        room.account == video.account
            && room.id == video.room_id
            && room.remote_id == video.remote_room
    })
}

fn same_video_file(a: &MessageFile, b: &MessageFile) -> bool {
    if let (Some(fa), Some(fb)) = (a.fid.as_deref(), b.fid.as_deref())
        && !fa.is_empty()
        && !fb.is_empty()
    {
        return fa == fb;
    }
    a.file_type == b.file_type
        && a.name == b.name
        && (a.name.is_some() || a.file_type.starts_with("video"))
}

fn extract_url(val: &Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        return (!s.trim().is_empty() && s != "error").then(|| s.trim().to_owned());
    }
    if let Some(arr) = val.as_array() {
        for item in arr {
            if let Some(found) = extract_url(item) {
                return Some(found);
            }
        }
    }
    if let Some(obj) = val.as_object() {
        for key in ["url", "downloadUrl", "data"] {
            if let Some(found) = obj.get(key).and_then(extract_url) {
                return Some(found);
            }
        }
    }
    None
}
