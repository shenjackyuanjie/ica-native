//! 文件收发、下载队列、URL 刷新、视频卡片与按会话自动下载（C13, D16, D18, D19）。

pub mod storage;

#[cfg(test)]
#[path = "transfers/tests/mod.rs"]
mod tests;

use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
    mpsc,
};

use cpui::{AppControl, FileDialog, FileDialogOutcome, IconName, Shortcut, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ica::{BridgeEvent, IcaCommand, types::files::MessageFile};
use crate::model::Chat;
use crate::windows;

pub type Result<T> = std::result::Result<T, &'static str>;

const DIALOG: &str = "ica-transfers-manager";
const VIDEO_DIALOG: &str = "ica-video-preview";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobStatus {
    ResolvingUrl,
    Downloading,
    Done,
    Failed,
}

pub struct TransferJob {
    pub id: u64,
    pub account: usize,
    pub file_name: String,
    pub url: Option<String>,
    pub folder: PathBuf,
    pub saved_name: Option<String>,
    pub expected_size: Option<u64>,
    pub progress: Arc<AtomicU64>,
    pub status: JobStatus,
    pub error: Option<String>,
    pub open_after: bool,
    rx: Option<mpsc::Receiver<std::result::Result<String, &'static str>>>,
}

#[derive(Clone)]
pub struct PendingResolve {
    pub job_id: u64,
}

#[derive(Clone)]
pub struct VideoPreview {
    pub account: usize,
    pub room_id: i64,
    pub remote_room: i64,
    pub remote_msg_id: String,
    pub file: MessageFile,
    pub opening: bool,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct RoomDownloadRule {
    pub auto_download: bool,
    pub path: String,
}

#[derive(Default)]
pub struct Transfers {
    open: bool,
    opening: bool,
    next_id: u64,
    pub jobs: Vec<TransferJob>,
    pub resolving: HashMap<String, PendingResolve>,
    pub video: Option<VideoPreview>,
    pub rules: HashMap<(usize, i64), RoomDownloadRule>,
    pub pending_save_as: Option<(usize, i64, MessageFile)>,
    pub pending_room_dir: Option<(usize, i64)>,
    pub rules_loaded: bool,
}

impl Transfers {
    pub fn update(&mut self, app: &mut AppControl<'_>) {
        let mut any_active = false;
        for job in &mut self.jobs {
            if job.status == JobStatus::Downloading
                && let Some(rx) = &job.rx
            {
                match rx.try_recv() {
                    Ok(Ok(saved_name)) => {
                        job.status = JobStatus::Done;
                        job.saved_name = Some(saved_name.clone());
                        job.rx = None;
                        if job.open_after {
                            let path = job.folder.join(&saved_name);
                            open_path_externally(&path);
                        }
                    }
                    Ok(Err(err)) => {
                        job.status = JobStatus::Failed;
                        job.error = Some(err.to_owned());
                        job.rx = None;
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        any_active = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        job.status = JobStatus::Failed;
                        job.error = Some("下载线程意外退出".into());
                        job.rx = None;
                    }
                }
            }
        }
        let _ = (app, any_active);
    }

    pub fn reset(&mut self, account: usize, _removed: bool) {
        self.resolving.clear();
        for job in &mut self.jobs {
            if job.account == account && job.status == JobStatus::ResolvingUrl {
                job.status = JobStatus::Failed;
                job.error = Some("连接已断开".into());
            }
        }
        if self.video.as_ref().is_some_and(|v| v.account == account) {
            self.video = None;
        }
    }
}

pub fn default_download_dir(chat: &Chat) -> PathBuf {
    resolve_download_dir(&chat.preferences.download_dir)
}

/// 下载目录优先级：自定义目录、环境变量、系统下载目录。
pub fn resolve_download_dir(download_dir: &str) -> PathBuf {
    let custom = download_dir.trim();
    if !custom.is_empty() {
        return PathBuf::from(custom);
    }
    if let Some(dir) = env::var_os("ICA_CPUI_DOWNLOADS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return dir;
    }
    #[cfg(windows)]
    if let Some(profile) = env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(profile).join("Downloads").join("ica-cpui");
    }
    env::temp_dir().join("ica-cpui-downloads")
}

fn rules_path() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("ICA_CPUI_PREFERENCES_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return Some(dir.join("room_downloads.json"));
    }
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    #[cfg(not(windows))]
    let base = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))?;
    Some(base.join("ica-cpui").join("room_downloads.json"))
}

pub fn ensure_rules_loaded(transfers: &mut Transfers) {
    if transfers.rules_loaded {
        return;
    }
    transfers.rules_loaded = true;
    let Some(path) = rules_path() else {
        return;
    };
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    if let Ok(parsed) = serde_json::from_slice::<Vec<(usize, i64, RoomDownloadRule)>>(&bytes) {
        for (acc, rid, rule) in parsed {
            transfers.rules.insert((acc, rid), rule);
        }
    }
}

fn save_rules(transfers: &Transfers) {
    let Some(path) = rules_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let list: Vec<(usize, i64, &RoomDownloadRule)> = transfers
        .rules
        .iter()
        .map(|((a, r), v)| (*a, *r, v))
        .collect();
    if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
        let _ = std::fs::write(path, bytes);
    }
}

pub fn toggle_room_auto_download(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    ensure_rules_loaded(&mut chat.transfers);
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let next = !room.auto_download.unwrap_or(false);
    room.auto_download = Some(next);
    let account = room.account;
    let remote_id = room.remote_id;
    let key = (account, remote_id);
    let rule = chat.transfers.rules.entry(key).or_default();
    rule.auto_download = next;
    if !rule.path.is_empty() {
        room.download_path = Some(rule.path.clone());
    }
    save_rules(&chat.transfers);

    if chat.bridge.is_some() {
        let uid = chat.account_uid(account);
        let _ = chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "setRoomAutoDownload".into(),
                args: vec![json!(remote_id), json!(next)],
                expect_ack: false,
            },
        );
    }
    ui.toast(if next {
        "已开启本会话自动下载文件"
    } else {
        "已关闭本会话自动下载文件"
    });
}

pub fn set_room_download_path(chat: &mut Chat, index: usize, folder: PathBuf) {
    ensure_rules_loaded(&mut chat.transfers);
    let Some(room) = chat.rooms.get_mut(index) else {
        return;
    };
    let path_str = folder.to_string_lossy().into_owned();
    room.download_path = Some(path_str.clone());
    let account = room.account;
    let remote_id = room.remote_id;
    let key = (account, remote_id);
    let rule = chat.transfers.rules.entry(key).or_default();
    rule.path = path_str.clone();
    save_rules(&chat.transfers);

    if chat.bridge.is_some() {
        let uid = chat.account_uid(account);
        let _ = chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "setRoomAutoDownloadPath".into(),
                args: vec![json!(remote_id), json!(path_str)],
                expect_ack: false,
            },
        );
    }
}

pub fn open_manager(chat: &mut Chat) {
    ensure_rules_loaded(&mut chat.transfers);
    chat.transfers.open = true;
    chat.transfers.opening = true;
}

pub fn open_video(chat: &mut Chat, index: usize, msg_id: u64, file: MessageFile) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let remote_msg_id = room
        .messages
        .iter()
        .find(|m| m.id == msg_id)
        .map(|m| m.remote_id.clone())
        .unwrap_or_default();
    chat.transfers.video = Some(VideoPreview {
        account: room.account,
        room_id: room.id,
        remote_room: room.remote_id,
        remote_msg_id,
        file,
        opening: true,
    });
}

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
    let remote_room = room.remote_id;
    let is_group = room.group;
    let room_path = room.download_path.clone();
    let target_dir = folder.unwrap_or_else(|| {
        room_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| default_download_dir(chat))
    });
    let file_name = file
        .name
        .clone()
        .filter(|s| storage::safe_name(s))
        .unwrap_or_else(|| "ica-download.bin".into());
    let expected = file.size.filter(|&n| n > 0).map(|n| n as u64);

    chat.transfers.next_id += 1;
    let job_id = chat.transfers.next_id;

    if !file.url.trim().is_empty() {
        let mut job = TransferJob {
            id: job_id,
            account,
            file_name: file_name.clone(),
            url: Some(file.url.clone()),
            folder: target_dir,
            saved_name: None,
            expected_size: expected,
            progress: Arc::new(AtomicU64::new(0)),
            status: JobStatus::Downloading,
            error: None,
            open_after,
            rx: None,
        };
        spawn_download(&mut job, ui);
        chat.transfers.jobs.insert(0, job);
        ui.toast(format!("开始下载：{file_name}"));
        return;
    }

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
    let uid = chat.account_uid(account);
    if is_group {
        chat.transfers.resolving.insert(
            format!("fm:{}:{fid}", remote_room.abs()),
            PendingResolve { job_id },
        );
        let _ = chat.send_command(
            uid,
            IcaCommand::FileManagerCall {
                gin: remote_room.abs(),
                event: "download".into(),
                args: vec![json!(fid)],
                expect_ack: true,
            },
        );
    } else {
        chat.transfers
            .resolving
            .insert(format!("pf:{fid}"), PendingResolve { job_id });
        let _ = chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "getPrivateFileUrl".into(),
                args: vec![json!(fid)],
                expect_ack: true,
            },
        );
    }
    ui.toast(format!("正在获取下载地址：{file_name}"));
}

fn spawn_download(job: &mut TransferJob, ui: &Ui<'_>) {
    let Some(url) = job.url.clone() else {
        return;
    };
    let folder = job.folder.clone();
    let name = job.file_name.clone();
    let expected = job.expected_size;
    let progress = job.progress.clone();
    let waker = ui.waker();
    let (tx, rx) = mpsc::channel();
    job.rx = Some(rx);
    std::thread::Builder::new()
        .name("ica-cpui-download".into())
        .spawn(move || {
            let res = (|| -> Result<String> {
                std::fs::create_dir_all(&folder).map_err(|_| "无法创建下载目录")?;
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "无法启动下载运行时")?;
                let bytes = rt.block_on(storage::fetch(&url, expected, &progress))?;
                storage::save(&folder, &name, &bytes)
            })();
            let _ = tx.send(res);
            waker.wake();
        })
        .ok();
}

fn spawn_download_silent(job: &mut TransferJob) {
    let Some(url) = job.url.clone() else {
        return;
    };
    let folder = job.folder.clone();
    let name = job.file_name.clone();
    let expected = job.expected_size;
    let progress = job.progress.clone();
    let (tx, rx) = mpsc::channel();
    job.rx = Some(rx);
    std::thread::Builder::new()
        .name("ica-cpui-autodl".into())
        .spawn(move || {
            let res = (|| -> Result<String> {
                std::fs::create_dir_all(&folder).map_err(|_| "无法创建下载目录")?;
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "无法启动下载运行时")?;
                let bytes = rt.block_on(storage::fetch(&url, expected, &progress))?;
                storage::save(&folder, &name, &bytes)
            })();
            let _ = tx.send(res);
        })
        .ok();
}

pub fn on_event(chat: &mut Chat, _uin: i64, event: &BridgeEvent) {
    ensure_rules_loaded(&mut chat.transfers);
    let name = event.name();
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);

    if name == "addMessage" {
        let remote_room = data.get("roomId").and_then(Value::as_i64);
        let msg = data.get("message").unwrap_or(data);
        if let Some(remote_id) = remote_room
            && let Some(room) = chat.rooms.iter().find(|r| r.remote_id == remote_id)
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
                    .map(PathBuf::from)
                    .unwrap_or_else(|| default_download_dir(chat));
                if let Some(files) = msg.get("files").and_then(Value::as_array) {
                    for f in files {
                        if let Ok(mf) = serde_json::from_value::<MessageFile>(f.clone()) {
                            let kind = mf.file_type.to_ascii_lowercase();
                            if kind != "image"
                                && !kind.starts_with("image/")
                                && !mf.url.trim().is_empty()
                                && storage::validate(&mf.url).is_ok()
                            {
                                chat.transfers.next_id += 1;
                                let mut job = TransferJob {
                                    id: chat.transfers.next_id,
                                    account: room.account,
                                    file_name: mf
                                        .name
                                        .clone()
                                        .filter(|s| storage::safe_name(s))
                                        .unwrap_or_else(|| "auto-file.bin".into()),
                                    url: Some(mf.url),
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
            }
        }
        return;
    }

    match name {
        "fileManagerResponse" if data["event"].as_str() == Some("download") => {
            let gin = data["gin"].as_i64().unwrap_or_default();
            let url = extract_url(&data["ack"]);
            let key = chat
                .transfers
                .resolving
                .keys()
                .find(|k| k.starts_with(&format!("fm:{gin}:")))
                .cloned();
            if let Some(key) = key
                && let Some(req) = chat.transfers.resolving.remove(&key)
                && let Some(job) = chat.transfers.jobs.iter_mut().find(|j| j.id == req.job_id)
            {
                if let Some(url) = url {
                    job.url = Some(url);
                    job.status = JobStatus::Downloading;
                    spawn_download_silent(job);
                } else {
                    job.status = JobStatus::Failed;
                    job.error = Some("无法获取群文件下载链接".into());
                }
            }
        }
        "socketApiResponse" if data["event"].as_str() == Some("getPrivateFileUrl") => {
            let url = extract_url(&data["ack"]);
            let key = chat
                .transfers
                .resolving
                .keys()
                .find(|k| k.starts_with("pf:"))
                .cloned();
            if let Some(key) = key
                && let Some(req) = chat.transfers.resolving.remove(&key)
                && let Some(job) = chat.transfers.jobs.iter_mut().find(|j| j.id == req.job_id)
            {
                if let Some(url) = url {
                    job.url = Some(url);
                    job.status = JobStatus::Downloading;
                    spawn_download_silent(job);
                } else {
                    job.status = JobStatus::Failed;
                    job.error = Some("无法获取私聊文件下载链接".into());
                }
            }
        }
        "socketApiResponse" if data["event"].as_str() == Some("getMsgNewURL") => {
            if let Some(url) = extract_url(&data["ack"])
                && let Some(video) = &mut chat.transfers.video
            {
                video.file.url = url;
                chat.status = "已刷新视频地址".into();
            }
        }
        "renewMessage" => {
            if let Some(id) = data["messageId"].as_str()
                && let Some(video) = &mut chat.transfers.video
                && video.remote_msg_id == id
                && let Some(files) = data.pointer("/message/files").and_then(Value::as_array)
                && let Some(first) = files.first()
                && let Ok(mf) = serde_json::from_value::<MessageFile>(first.clone())
                && !mf.url.is_empty()
            {
                video.file = mf;
            }
        }
        _ => {}
    }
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

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    ensure_rules_loaded(&mut chat.transfers);
    if ui.shortcut_pressed(Shortcut::command('d').shift()) {
        open_manager(chat);
    }

    if let Some((acc, rid, file)) = chat.transfers.pending_save_as.clone()
        && let Some(index) = chat
            .rooms
            .iter()
            .position(|r| r.account == acc && r.id == rid)
    {
        match ui.file_dialog_outcome(("transfer-save-as", rid)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.transfers.pending_save_as = None;
                if let Some(folder) = paths.first() {
                    start_download(ui, chat, index, &file, Some(folder.clone()), false);
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.transfers.pending_save_as = None;
            }
            Some(_) | None => {}
        }
    }

    if let Some((acc, rid)) = chat.transfers.pending_room_dir
        && let Some(index) = chat
            .rooms
            .iter()
            .position(|r| r.account == acc && r.id == rid)
    {
        match ui.file_dialog_outcome(("transfer-room-dir", rid)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.transfers.pending_room_dir = None;
                if let Some(folder) = paths.first() {
                    set_room_download_path(chat, index, folder.clone());
                    ui.toast("已更新本会话下载目录").success();
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.transfers.pending_room_dir = None;
            }
            Some(_) | None => {}
        }
    }

    show_video_dialog(ui, chat);
    show_manager_dialog(ui, chat);
}

fn show_video_dialog(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(mut video) = chat.transfers.video.take() else {
        if ui.is_dialog_open(VIDEO_DIALOG) {
            ui.close_dialog(VIDEO_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut video.opening) {
        ui.open_dialog(VIDEO_DIALOG);
    }
    let mut close = false;
    let mut download_open = false;
    let mut save_as = false;
    let mut refresh_url = false;
    let name = video.file.name.as_deref().unwrap_or("视频附件").to_owned();
    let size_text = video
        .file
        .size
        .filter(|&s| s > 0)
        .map(|s| format!("{:.2} MiB", s as f64 / (1024.0 * 1024.0)))
        .unwrap_or_else(|| "未知大小".into());

    let accent = ui.theme().accent;
    ui.dialog(VIDEO_DIALOG)
        .title(format!("视频预览 · {name}"))
        .children(|ui| {
            ui.column().w(420).gap(10).children(|ui| {
                ui.row().gap(8).items_center().children(|ui| {
                    ui.icon(IconName::Video).size(24).text_color(accent);
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.text(&name).font_semibold().truncate();
                        ui.text(format!("大小：{size_text}")).text_sm().muted();
                    });
                });
                if !video.file.url.is_empty() {
                    ui.text(&video.file.url)
                        .text_sm()
                        .muted()
                        .line_clamp(3)
                        .selectable();
                } else {
                    ui.text("暂无直链，可尝试刷新地址").text_sm().muted();
                }
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    if ui.button("下载并打开").primary().small().clicked() {
                        download_open = true;
                    }
                    if ui.button("另存为").outline().small().clicked() {
                        save_as = true;
                    }
                    if !video.file.url.is_empty()
                        && ui.button("复制链接").outline().small().clicked()
                    {
                        ui.copy_text(&video.file.url);
                        ui.toast("已复制视频地址");
                    }
                    if chat.bridge.is_some()
                        && !video.remote_msg_id.is_empty()
                        && ui.button("刷新地址").outline().small().clicked()
                    {
                        refresh_url = true;
                    }
                    ui.spacer();
                    if ui.button("关闭").ghost().small().clicked() {
                        close = true;
                    }
                });
            });
        });

    let room_idx = chat
        .rooms
        .iter()
        .position(|r| r.account == video.account && r.id == video.room_id);
    if download_open && let Some(idx) = room_idx {
        start_download(ui, chat, idx, &video.file, None, true);
    }
    if save_as && room_idx.is_some() {
        chat.transfers.pending_save_as = Some((video.account, video.room_id, video.file.clone()));
        ui.show_file_dialog(
            ("transfer-save-as", video.room_id),
            FileDialog::open_folder().title("选择保存视频的文件夹"),
        );
    }
    if refresh_url && let Some(idx) = room_idx {
        let uid = chat.account_uid(video.account);
        let _ = chat.send_command(
            uid,
            IcaCommand::RenewMessage {
                room_id: video.remote_room,
                message_id: video.remote_msg_id.clone(),
            },
        );
        let _ = chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "getMsgNewURL".into(),
                args: vec![json!(video.remote_msg_id)],
                expect_ack: true,
            },
        );
        let _ = idx;
        ui.toast("已请求刷新视频地址");
    }

    if close || !ui.is_dialog_open(VIDEO_DIALOG) {
        ui.close_dialog(VIDEO_DIALOG);
        return;
    }
    chat.transfers.video = Some(video);
}

fn show_manager_dialog(ui: &mut Ui<'_>, chat: &mut Chat) {
    if std::mem::take(&mut chat.transfers.opening) {
        ui.open_dialog(DIALOG);
    }
    if !chat.transfers.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    }

    let current_index = windows::index(chat, ui.window());
    let mut close = false;
    let mut clear_done = false;
    let mut toggle_auto = false;
    let mut pick_dir = false;

    let auto_enabled = current_index
        .and_then(|i| chat.rooms.get(i))
        .and_then(|r| {
            r.auto_download.or_else(|| {
                chat.transfers
                    .rules
                    .get(&(r.account, r.remote_id))
                    .map(|rule| rule.auto_download)
            })
        })
        .unwrap_or(false);
    let room_dir = current_index
        .and_then(|i| chat.rooms.get(i))
        .and_then(|r| {
            r.download_path.clone().or_else(|| {
                chat.transfers
                    .rules
                    .get(&(r.account, r.remote_id))
                    .map(|rule| rule.path.clone())
                    .filter(|s| !s.is_empty())
            })
        })
        .unwrap_or_else(|| default_download_dir(chat).to_string_lossy().into_owned());

    let any_active = chat
        .transfers
        .jobs
        .iter()
        .any(|j| matches!(j.status, JobStatus::Downloading | JobStatus::ResolvingUrl));
    if any_active {
        ui.request_repaint_after(std::time::Duration::from_millis(120));
    }

    let height = (ui.window_size().1 - 160.0).clamp(260.0, 520.0);
    let t = ui.theme();
    ui.dialog(DIALOG)
        .title("文件传输与自动下载")
        .children(|ui| {
            ui.column().w(480).h(height).gap(10).children(|ui| {
                if current_index.is_some() {
                    ui.column()
                        .w_fill()
                        .p(8)
                        .gap(6)
                        .rounded(8)
                        .bg(t.muted)
                        .children(|ui| {
                            ui.row().w_fill().items_center().gap(8).children(|ui| {
                                let mut auto = auto_enabled;
                                if ui.switch(&mut auto, "当前会话收到文件时自动下载").changed()
                                {
                                    toggle_auto = true;
                                }
                                ui.spacer();
                                if ui.button("设置下载目录").outline().small().clicked() {
                                    pick_dir = true;
                                }
                            });
                            ui.text(format!("保存目录：{room_dir}"))
                                .text_sm()
                                .muted()
                                .truncate();
                        });
                }
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(format!("下载任务 ({})", chat.transfers.jobs.len()))
                        .font_semibold();
                    ui.spacer();
                    if ui.button("清理已完成").ghost().small().clicked() {
                        clear_done = true;
                    }
                    if ui.button("关闭").ghost().small().clicked() {
                        close = true;
                    }
                });
                ui.scroll().fill().gap(6).children(|ui| {
                    if chat.transfers.jobs.is_empty() {
                        ui.text("暂无下载任务").muted().text_sm();
                        return;
                    }
                    for job in &chat.transfers.jobs {
                        let loaded = job.progress.load(Ordering::Relaxed);
                        let status_text = match job.status {
                            JobStatus::ResolvingUrl => "正在获取地址…".into(),
                            JobStatus::Downloading => match job.expected_size {
                                Some(total) if total > 0 => format!(
                                    "下载中 {} / {} KiB",
                                    loaded.div_ceil(1024),
                                    total.div_ceil(1024)
                                ),
                                _ => format!("下载中 {} KiB", loaded.div_ceil(1024)),
                            },
                            JobStatus::Done => format!(
                                "已完成：{}",
                                job.saved_name.as_deref().unwrap_or(&job.file_name)
                            ),
                            JobStatus::Failed => {
                                format!("失败：{}", job.error.as_deref().unwrap_or("未知错误"))
                            }
                        };
                        ui.key(("tx-job", job.id), |ui| {
                            ui.row()
                                .w_fill()
                                .p(8)
                                .gap(8)
                                .rounded(6)
                                .bg(t.muted)
                                .items_center()
                                .children(|ui| {
                                    ui.icon(IconName::File).size(18).text_color(t.accent);
                                    ui.column().w_fill().gap(2).children(|ui| {
                                        ui.text(&job.file_name).font_medium().truncate();
                                        ui.text(&status_text).text_sm().muted().truncate();
                                    });
                                    if job.status == JobStatus::Done
                                        && ui.button("打开目录").ghost().small().clicked()
                                    {
                                        open_path_externally(&job.folder);
                                    }
                                });
                        });
                    }
                });
            });
        });

    if toggle_auto && let Some(idx) = current_index {
        toggle_room_auto_download(ui, chat, idx);
    }
    if pick_dir
        && let Some(idx) = current_index
        && let Some(r) = chat.rooms.get(idx)
    {
        chat.transfers.pending_room_dir = Some((r.account, r.id));
        ui.show_file_dialog(
            ("transfer-room-dir", r.id),
            FileDialog::open_folder().title("选择本会话下载目录"),
        );
    }
    if clear_done {
        chat.transfers
            .jobs
            .retain(|j| matches!(j.status, JobStatus::Downloading | JobStatus::ResolvingUrl));
    }
    if close || !ui.is_dialog_open(DIALOG) {
        chat.transfers.open = false;
        ui.close_dialog(DIALOG);
    }
}

pub fn open_path_externally(path: &Path) {
    let app = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(app).arg(path).spawn();
}
