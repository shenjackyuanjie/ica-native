//! 下载队列：启动任务、线程回执与 Bridge 事件。

use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicU64, mpsc};

use cpui::Ui;
use serde_json::{Value, json};

use crate::ica::{BridgeEvent, IcaCommand, types::files::MessageFile};
use crate::model::Chat;
use crate::transfers::{
    JobStatus, PendingResolve, Result, TransferJob, default_download_dir,
    rules::ensure_rules_loaded, storage,
};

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
