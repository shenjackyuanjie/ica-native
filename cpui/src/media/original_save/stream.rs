//! 写入临时文件并在验证后发布；整个响应始终只按块处理。

use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use image::ImageFormat;
use reqwest::{Client, Url};
use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;

use super::Error;
use crate::{
    ica::BridgeHandle,
    media::{LoadError, Quality, Remote, nt::image_response},
};

const SIGNATURE_BYTES: usize = 16;

pub struct Staged {
    file: NamedTempFile,
    extension: &'static str,
    pub bytes: u64,
}

impl Staged {
    pub fn publish(mut self) -> Result<(), Error> {
        let directory = self.file.path().parent().ok_or(Error::Disk)?.to_owned();
        for ordinal in 0..1_000 {
            let basename = if ordinal == 0 {
                "image".to_owned()
            } else {
                format!("image ({ordinal})")
            };
            let path = directory.join(format!("{basename}.{}", self.extension));
            match self.file.persist_noclobber(path) {
                Ok(_) => return Ok(()),
                Err(failure) if failure.error.kind() == ErrorKind::AlreadyExists => {
                    self.file = failure.file;
                }
                Err(_) => return Err(Error::Disk),
            }
        }
        Err(Error::Disk)
    }
}

fn extension(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        ImageFormat::Png => Some("png"),
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::WebP => Some("webp"),
        ImageFormat::Gif => Some("gif"),
        _ => None,
    }
}

/// 演示状态模拟超限，用户实际另存的仍是体积很小的合成原图。
pub fn stage_demo(bytes: &[u8], directory: &Path) -> Result<Staged, Error> {
    crate::media::transfers::storage::local(directory).map_err(|_| Error::Disk)?;
    let directory = directory.canonicalize().map_err(|_| Error::Disk)?;
    crate::media::transfers::storage::local(&directory).map_err(|_| Error::Disk)?;
    let extension = extension(bytes).ok_or(Error::Unavailable)?;
    let mut file = tempfile::Builder::new()
        .prefix(".ica-original-")
        .tempfile_in(directory)
        .map_err(|_| Error::Disk)?;
    file.write_all(bytes).map_err(|_| Error::Disk)?;
    Ok(Staged {
        file,
        extension,
        bytes: bytes.len() as u64,
    })
}

// None 表示 QQ 没有该规格或 HTTP 200 返回了过期 JSON；只有这样的响应能走原身份刷新。
pub async fn stage(
    mut response: reqwest::Response,
    directory: &Path,
    limit: u64,
) -> Result<Option<Staged>, Error> {
    let declared = response.content_length();
    if declared.is_some_and(|bytes| bytes > limit) {
        return Err(Error::Limit);
    }
    let mut received = 0u64;
    let mut signature = [0; SIGNATURE_BYTES];
    let mut signature_len = 0;
    let mut pending = None;
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Network)? {
        received = received.saturating_add(chunk.len() as u64);
        if received > limit {
            return Err(Error::Limit);
        }
        let skip = if pending.is_none() {
            let take = (SIGNATURE_BYTES - signature_len).min(chunk.len());
            signature[signature_len..signature_len + take].copy_from_slice(&chunk[..take]);
            signature_len += take;
            if signature_len < SIGNATURE_BYTES {
                continue;
            }
            let Some(extension) = extension(&signature) else {
                return Ok(None);
            };
            // Tokio 文件先关闭，NamedTempFile 再发布或清理；不在界面线程写响应正文。
            let temp = tempfile::Builder::new()
                .prefix(".ica-original-")
                .tempfile_in(directory)
                .map_err(|_| Error::Disk)?;
            let mut writer = tokio::fs::File::from_std(temp.reopen().map_err(|_| Error::Disk)?);
            writer
                .write_all(&signature)
                .await
                .map_err(|_| Error::Disk)?;
            pending = Some((writer, temp, extension));
            take
        } else {
            0
        };
        if let Some((writer, _, _)) = &mut pending {
            writer
                .write_all(&chunk[skip..])
                .await
                .map_err(|_| Error::Disk)?;
        }
    }
    if declared.is_some_and(|length| received != length) {
        return Err(Error::Network);
    }
    let Some((writer, file, extension)) = pending else {
        return Ok(None);
    };
    writer.sync_all().await.map_err(|_| Error::Disk)?;
    drop(writer);
    Ok(Some(Staged {
        file,
        extension,
        bytes: received,
    }))
}

pub async fn fetch(
    remote: Remote,
    handle: BridgeHandle,
    directory: PathBuf,
    limit: u64,
) -> Result<Staged, Error> {
    if cfg!(test) {
        return Err(Error::Network);
    }
    crate::media::transfers::storage::local(&directory).map_err(|_| Error::Disk)?;
    let directory = tokio::fs::canonicalize(directory)
        .await
        .map_err(|_| Error::Disk)?;
    crate::media::transfers::storage::local(&directory).map_err(|_| Error::Disk)?;
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| Error::Network)?;
    // 仅无文件交回 None 让 recover 尝试刷新；已超限、写入失败等不重发。
    let (staged, _) = remote
        .recover(&handle, Quality::Original, |url: Url| {
            let client = &client;
            let directory = directory.as_path();
            async move {
                let Some(response) = image_response(client, url).await? else {
                    return Ok(None);
                };
                Ok(match stage(response, directory, limit).await {
                    Ok(Some(value)) => Some(Ok(value)),
                    Ok(None) => None,
                    Err(error) => Some(Err(error)),
                })
            }
        })
        .await
        .map_err(|_: LoadError| Error::Network)?;
    staged
}
