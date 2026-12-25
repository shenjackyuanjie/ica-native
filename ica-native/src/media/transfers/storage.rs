//! 网络响应不能指定目录。只在用户选定的目录中以安全、单一文件名排他创建。
use crate::media::transfers::Result;
use reqwest::{Client, Url, redirect};
use std::{
    fs::{File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Component, Path},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

pub const LIMIT: u64 = 64 * 1024 * 1024;
/// 普通聊天附件由 Bridge 分片流式接收，不需要把完整文件读进 GUI 内存；
/// 参照 Electron 的文件通道放宽到 4 GiB，实际可用上限仍由文件系统和 Bridge 决定。
pub const CHAT_UPLOAD_LIMIT: u64 = 4 * 1024 * 1024 * 1024;

pub fn safe_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 220
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| {
            c.is_control()
                || "<>:\"/\\|?*".contains(c)
                || matches!(c,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && !matches!(
            stem.as_str(),
            "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|tail| tail.chars().count() == 1 && "0123456789¹²³".contains(tail))
        })
}

pub fn local(path: &Path) -> Result<()> {
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
    {
        return Err("请选择本地磁盘路径");
    }
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("路径无效");
    }
    Ok(())
}

pub fn source(path: &Path) -> Result<(&str, u64)> {
    source_with_limit(path, LIMIT)
}

/// 校验普通聊天附件的来源；与群文件的内存读取上限分开，允许分片流式上传大文件。
pub fn source_for_chat(path: &Path) -> Result<(&str, u64)> {
    source_for_chat_with_limit(path, CHAT_UPLOAD_LIMIT)
}

/// 按调用方提供的配置上限校验普通聊天附件。
pub fn source_for_chat_with_limit(path: &Path, limit: u64) -> Result<(&str, u64)> {
    source_with_limit(path, limit.clamp(1, CHAT_UPLOAD_LIMIT))
}

fn source_with_limit(path: &Path, limit: u64) -> Result<(&str, u64)> {
    local(path)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| safe_name(s))
        .ok_or("请先将文件改为安全的普通文件名")?;
    let meta = path.symlink_metadata().map_err(|_| "无法查看文件")?;
    if !meta.is_file() || !(1..=limit).contains(&meta.len()) {
        return Err(if limit == LIMIT {
            "仅支持非空普通文件，最大 64 MiB"
        } else {
            "文件超过当前普通附件上传上限"
        });
    }
    Ok((name, meta.len()))
}

pub fn load(path: &Path, expected: u64) -> Result<Arc<[u8]>> {
    if source(path)?.1 != expected {
        return Err("文件已变化，请重新选择");
    }
    let mut data = Vec::with_capacity(expected as usize);
    File::open(path)
        .and_then(|f| f.take(expected + 1).read_to_end(&mut data))
        .map_err(|_| "文件读取失败")?;
    if data.len() as u64 != expected {
        return Err("读取期间文件大小已变化");
    }
    Ok(data.into())
}

/// 发送普通聊天附件时交出已打开的句柄，网络任务不再按路径重新打开文件。
pub fn open_source(path: &Path, expected: u64) -> Result<File> {
    if source_for_chat(path)?.1 != expected {
        return Err("文件已变化，请重新选择");
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).map_err(|_| "文件读取失败")?;
    let meta = file.metadata().map_err(|_| "无法查看文件")?;
    if !meta.is_file() || meta.len() != expected {
        return Err("文件已变化，请重新选择");
    }
    Ok(file)
}

pub fn validate(link: &str) -> Result<Url> {
    let invalid = "下载地址不受支持，仅允许 QQ 文件服务地址";
    if link.len() > 8192 || link.contains('\\') || link.chars().any(|c| c.is_control()) {
        return Err(invalid);
    }
    let url = Url::parse(link).map_err(|_| invalid)?;
    let host = url.domain().ok_or(invalid)?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !matches!(url.port(), None | Some(8080))
        || ![".qq.com", ".qq.com.cn", ".qpic.cn", ".gtimg.cn"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
    {
        return Err(invalid);
    }
    Ok(url)
}

pub async fn fetch(
    link: &str,
    expected: Option<u64>,
    progress: &AtomicU64,
    response_size: &AtomicU64,
) -> Result<Vec<u8>> {
    let url = validate(link)?;
    let host = url.host_str().unwrap_or("unknown").to_owned();
    tracing::info!(host = %host, expected = ?expected, "文件下载开始");
    let client = Client::builder()
        .redirect(redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|error| {
            tracing::error!(
                host = %host,
                error = %crate::app::logging::request_error(error),
                "文件下载客户端初始化失败"
            );
            "无法启动下载"
        })?;
    let response = client.get(url).send().await.map_err(|error| {
        tracing::warn!(
            host = %host,
            error = %crate::app::logging::request_error(error),
            "文件下载请求失败"
        );
        "无法连接文件服务"
    })?;
    read_response(response, &host, expected, progress, response_size).await
}

pub async fn read_response(
    mut response: reqwest::Response,
    host: &str,
    expected: Option<u64>,
    progress: &AtomicU64,
    response_size: &AtomicU64,
) -> Result<Vec<u8>> {
    let status = response.status();
    if status != reqwest::StatusCode::OK {
        tracing::warn!(host = %host, status = status.as_u16(), "文件下载返回异常状态");
        return Err("下载失败或地址已过期，请重新获取");
    }
    let cap = expected.unwrap_or(LIMIT).min(LIMIT);
    let content_length = response.content_length().unwrap_or_default();
    if content_length > cap {
        tracing::warn!(
            host = %host,
            bytes = content_length,
            limit = cap,
            "文件响应超过大小限制"
        );
        return Err("文件超过大小限制或与声明不符");
    }
    response_size.store(content_length, Ordering::Relaxed);
    let mut data = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if data.len() + chunk.len() > cap as usize {
                    tracing::warn!(
                        host = %host,
                        bytes = data.len(),
                        limit = cap,
                        "文件下载数据超过大小限制"
                    );
                    return Err("文件超过大小限制或与声明不符");
                }
                data.extend_from_slice(&chunk);
                // 发布已接收的字节时同时让此前记录的响应长度对 UI 可见。
                progress.store(data.len() as u64, Ordering::Release);
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(
                    host = %host,
                    bytes = data.len(),
                    error = %crate::app::logging::request_error(error),
                    "文件下载中断"
                );
                return Err("下载中断");
            }
        }
    }
    if data.is_empty() || expected.is_some_and(|n| n != data.len() as u64) {
        tracing::warn!(
            host = %host,
            bytes = data.len(),
            expected = ?expected,
            "文件下载结果为空或大小不符"
        );
        return Err("文件为空或不完整，未保存");
    }
    tracing::info!(host = %host, bytes = data.len(), "文件下载完成");
    Ok(data)
}

pub fn save(folder: &Path, name: &str, data: &[u8]) -> Result<String> {
    local(folder)?;
    if !safe_name(name) || !folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("文件名或保存目录无效");
    }
    let (stem, ext) = name.rfind('.').map_or((name, ""), |i| name.split_at(i));
    for serial in 0..1000 {
        let actual = if serial == 0 {
            name.to_owned()
        } else {
            format!("{stem} ({serial}){ext}")
        };
        let target = folder.join(&actual);
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("无法创建文件，请检查目录和写入权限"),
        };
        if file.write_all(data).and_then(|()| file.sync_all()).is_err() {
            drop(file);
            let _ = std::fs::remove_file(&target);
            return Err("写入失败，请检查磁盘空间");
        }
        return Ok(actual);
    }
    Err("同名文件太多，请更换目录")
}
