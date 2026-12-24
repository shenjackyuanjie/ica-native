//! 闪传文件集上传流程：登记元数据、分片上传、提交并等待 Bridge 回执。
//!
//! `upload` 只通过 `Control` 与 Bridge 通信，文件内容直接发送到 QQ 官方分片端点；
//! 任务标识和临时凭据不会进入持久化配置或消息模型。

use super::{
    draft::{self, Entry},
    slice::{self, Uploader},
    valid_id,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, oneshot, watch};

pub const MAX_TOTAL: u64 = 100 * 1024 * 1024 * 1024;
const BATCH_SIZE: usize = 100;
const MISSING_TASK: &str = "Bridge 未返回有效的任务标识，请先核对远端结果再新建";
const WRONG_FILES: &str = "Bridge 的登记结果与本地清单不一致，未提交文件集";

#[derive(Clone, Copy)]
pub enum Progress {
    /// 正在计算本地文件摘要。
    Hash(usize, usize),
    /// 已向 Bridge 请求创建文件集。
    Create,
    /// 正在分批登记文件元数据。
    Register,
    /// 正在上传分片；参数依次为已完成字节、总字节、当前文件序号、文件总数。
    Upload(u64, u64, usize, usize),
    /// 已登记并上传，正在提交文件集。
    Submit,
}

/// Bridge 查询请求及其一次性回执通道。
pub struct Control {
    /// Bridge 资源查询参数。
    pub request: Value,
    /// 对应查询的一次性回执。
    pub reply: oneshot::Sender<Result<Value, String>>,
}

#[derive(Deserialize, Serialize)]
struct Task {
    fileset_id: String,
    task_id: String,
}

#[derive(Deserialize)]
struct Created {
    #[serde(flatten)]
    task: Task,
    share_link: Option<String>,
    expire_time: Option<i64>,
    expire_left_time: Option<i64>,
}

/// 上传完成后供界面显示和发送卡片使用的结果摘要。
pub struct Completed {
    /// Bridge 返回的文件集 ID。
    pub id: String,
    /// 文件集显示名。
    pub name: String,
    /// 可选的分享链接。
    pub link: Option<String>,
    /// 远端过期时间（Unix 秒）。
    pub expiry: Option<i64>,
    /// 文件数量。
    pub count: usize,
    /// 文件总字节数。
    pub size: u64,
}

#[derive(Deserialize)]
struct Ticket {
    upload_id: String,
    ukey: String,
    appid: u32,
    file_id: String,
}

#[derive(Serialize)]
struct Metadata {
    cli_fileid: String,
    parent_id: String,
    depth: usize,
    name: String,
    cli_file_index: usize,
    is_dir: bool,
    file_type: u32,
    file_size: u64,
    file_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    md5: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha1: Option<String>,
}

fn id() -> String {
    let mut bytes = rand::random::<[u8; 16]>();
    bytes[6] = bytes[6] & 15 | 64;
    bytes[8] = bytes[8] & 63 | 128;
    let id = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &id[..8],
        &id[8..12],
        &id[12..16],
        &id[16..20],
        &id[20..]
    )
}

async fn call(
    control: &mpsc::UnboundedSender<Control>,
    request: Value,
    failure: &'static str,
) -> Result<Value, &'static str> {
    let (reply, rx) = oneshot::channel();
    control
        .send(Control { request, reply })
        .map_err(|_| failure)?;
    // Bridge 错误可能包含敏感字段；只映射本地阶段提示，不转存或展示远端原文。
    rx.await.map_err(|_| failure)?.map_err(|_| failure)
}

/// 执行一个文件集上传任务，并在每个不可逆阶段前校验 Bridge 回执。
pub async fn upload(
    entries: Vec<Entry>,
    title: String,
    control: mpsc::UnboundedSender<Control>,
    progress: watch::Sender<Progress>,
    task_id: Arc<Mutex<Option<String>>>,
    uploader: Uploader,
) -> Result<Completed, &'static str> {
    let count = entries.iter().filter(|e| !e.directory()).count();
    let size = entries
        .iter()
        .map(|e| e.size)
        .try_fold(0_u64, u64::checked_add)
        .filter(|s| *s <= MAX_TOTAL)
        .ok_or("本客户端一次最多处理 100 GiB 的闪传文件")?;
    if count == 0 {
        return Err("请至少添加一个文件");
    }
    let mut ids = HashMap::<&str, usize>::new();
    let mut metadata = Vec::<Metadata>::with_capacity(entries.len());
    let mut sources = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let (parent, name) = entry
            .relative
            .rsplit_once('/')
            .unwrap_or(("", &entry.relative));
        let parent_index = ids.get(parent).copied();
        let mut item = Metadata {
            cli_fileid: id(),
            parent_id: parent_index.map_or_else(String::new, |p| metadata[p].cli_fileid.clone()),
            depth: entry.relative.split('/').count(),
            name: name.to_owned(),
            cli_file_index: index + 1,
            is_dir: entry.directory(),
            file_type: if entry.directory() {
                25
            } else {
                draft::file_type(name)
            },
            file_size: entry.size,
            file_count: 0,
            md5: None,
            sha1: None,
        };
        if let Some(path) = &entry.source {
            progress.send_replace(Progress::Hash(sources.len() + 1, count));
            let source = slice::prepare(path, entry.size).await?;
            item.md5 = Some(source.md5.clone());
            item.sha1 = Some(source.sha1.clone());
            sources.insert(item.cli_fileid.clone(), (path, source));
        }
        ids.insert(&entry.relative, index);
        metadata.push(item);
    }
    for (index, entry) in entries.iter().enumerate().rev() {
        if let Some((parent, _)) = entry.relative.rsplit_once('/') {
            let parent_index = ids[parent];
            metadata[parent_index].file_size += metadata[index].file_size;
            metadata[parent_index].file_count += 1;
        }
    }
    let name = if title.trim().is_empty() {
        metadata[0].name.clone()
    } else {
        title.trim().to_owned()
    };
    progress.send_replace(Progress::Create);
    let reply = call(
        &control,
        json!({"action":"create", "name":name, "options":{
            "total_file_count":count, "total_file_size":size,
            "first_level_item_count":metadata.iter().filter(|e| e.parent_id.is_empty()).count()
        }}),
        "Bridge 未确认创建，文件集可能已在远端建立；请先核对再重试",
    )
    .await?;
    let created: Created = serde_json::from_value(reply).map_err(|_| MISSING_TASK)?;
    if !valid_id(&created.task.fileset_id) || !valid_id(&created.task.task_id) {
        return Err(MISSING_TASK);
    }
    *task_id.lock().expect("上传任务标识锁") = Some(created.task.task_id.clone());
    let expiry = created.expire_time.filter(|t| *t > 0).or_else(|| {
        created
            .expire_left_time
            .filter(|t| *t > 0)
            .and_then(|t| super::now().checked_add(t))
    });
    let expired = || expiry.is_some_and(|t| t <= super::now());
    if expired() {
        return Err("文件集已过期，未提交；请重新上传");
    }
    progress.send_replace(Progress::Register);
    let mut files = Vec::new();
    for (index, batch) in metadata.chunks(BATCH_SIZE).enumerate() {
        let offset = index * BATCH_SIZE;
        let response = call(
            &control,
            json!({"action":"add_files", "task":created.task, "metadata":batch,
            "metadata_offset":offset, "metadata_total":metadata.len()}),
            "Bridge 未确认登记文件，未提交文件集；请重新上传",
        )
        .await?;
        let rows = response.as_array().ok_or(WRONG_FILES)?;
        if offset + batch.len() < metadata.len() && !rows.is_empty() {
            return Err(WRONG_FILES);
        }
        files.extend(rows.iter().cloned());
    }
    // 先校验整份回执，再上传任何文件，防止遗漏、重复或跨文件集关联。
    let expected: HashMap<_, _> = metadata
        .iter()
        .map(|m| (m.cli_fileid.as_str(), m.is_dir))
        .collect();
    let mut seen = HashSet::new();
    if files.len() != expected.len()
        || files.iter().any(|file| {
            let Some(id) = file["cli_fileid"].as_str() else {
                return true;
            };
            file["is_dir"]
                .as_bool()
                .zip(expected.get(id).copied())
                .is_none_or(|(got, want)| got != want)
                || !seen.insert(id)
                || file["fileset_id"]
                    .as_str()
                    .is_some_and(|value| value != created.task.fileset_id)
        })
    {
        return Err(WRONG_FILES);
    }
    let mut uploaded = 0;
    let mut completed = 0;
    for file in files {
        if file["is_dir"].as_bool() == Some(true) {
            continue;
        }
        if expired() {
            return Err("文件集已过期，未提交；请重新上传");
        }
        let (path, source) = &sources[file["cli_fileid"].as_str().ok_or(WRONG_FILES)?];
        progress.send_replace(Progress::Upload(uploaded, size, completed, count));
        let response = call(
            &control,
            json!({"action":"apply_upload", "task":created.task, "file":file, "source":{
                "name": file["name"], "size":source.size, "md5":source.md5, "sha1":source.sha1
            }}),
            "Bridge 未签发上传凭证或任务已失效，请重新上传",
        )
        .await?;
        let ticket: Ticket = serde_json::from_value(response)
            .map_err(|_| "Bridge 返回的上传凭证无效，请重新上传")?;
        if !valid_id(&ticket.upload_id)
            || ticket.file_id.is_empty()
            || (!ticket.ukey.is_empty() && ticket.appid == 0)
        {
            return Err("Bridge 返回的上传凭证无效，请重新上传");
        }
        // 空凭证是官方秒传协议，零字节也由控制协议完成，不发 HTTP 文件体。
        if !ticket.ukey.is_empty() && source.size != 0 {
            uploader
                .put(path, source, &ticket.ukey, ticket.appid, expiry, |bytes| {
                    progress.send_replace(Progress::Upload(
                        uploaded + bytes,
                        size,
                        completed,
                        count,
                    ));
                })
                .await?;
        }
        let upload_id = ticket.upload_id;
        drop(ticket.ukey);
        if expired() {
            return Err("文件集已过期，未提交；请重新上传");
        }
        call(
            &control,
            json!({"action":"complete_file", "upload_id":upload_id}),
            "Bridge 未确认文件同步，未提交文件集；请重新上传",
        )
        .await?;
        uploaded += source.size;
        completed += 1;
        progress.send_replace(Progress::Upload(uploaded, size, completed, count));
    }
    if expired() {
        return Err("文件集已过期，未提交；请重新上传");
    }
    progress.send_replace(Progress::Submit);
    call(
        &control,
        json!({"action":"submit", "task_id":created.task.task_id}),
        "Bridge 未确认最终提交；请先核对远端结果，避免重复创建",
    )
    .await?;
    let link = created.share_link.and_then(|link| {
        let url = reqwest::Url::parse(&link).ok()?;
        crate::features::resources::flash_share(&url)
    });
    Ok(Completed {
        id: created.task.fileset_id,
        name,
        link,
        expiry,
        count,
        size,
    })
}
