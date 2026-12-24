//! QQ 官方 sliceupload：只发送定长分片，凭据及摘要清单仅在本次任务内存中使用。

use md5::Md5;
use reqwest::{Client, Url, redirect::Policy};
use sha1::{
    Digest, Sha1,
    digest::{block_api::CoreProxy, common::hazmat::SerializableState},
};
use std::{path::Path, time::Duration};
use tokio::{fs::File, io::AsyncReadExt};

const CHUNK: usize = 1024 * 1024;
const ENDPOINT: &str = "https://multimedia.qfile.qq.com/sliceupload";
const FILE_CHANGED: &str = "所选文件无法读取或已变动，请重新选择后再上传";
const INVALID_REPLY: &str = "QQ 未确认当前分片，上传未完成";

/// 一个已读取并计算摘要的本地文件，可安全交给分片上传器复用。
pub struct Source {
    /// 文件大小；上传前会再次核对路径的当前大小。
    pub size: u64,
    /// 整个文件的 MD5 十六进制摘要。
    pub md5: String,
    /// 整个文件的 SHA-1 十六进制摘要。
    pub sha1: String,
    states: Vec<[u8; 20]>,
    chunks: Vec<[u8; 20]>,
}

async fn open(path: &Path, size: u64) -> Result<File, &'static str> {
    let entry = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|_| FILE_CHANGED)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if entry.file_attributes() & 0x400 != 0 {
            return Err(FILE_CHANGED);
        }
    }
    if !entry.is_file() || entry.len() != size {
        return Err(FILE_CHANGED);
    }
    let file = File::open(path).await.map_err(|_| FILE_CHANGED)?;
    let stat = file.metadata().await.map_err(|_| FILE_CHANGED)?;
    if !stat.is_file() || stat.len() != size {
        return Err(FILE_CHANGED);
    }
    Ok(file)
}

pub async fn prepare(path: &Path, size: u64) -> Result<Source, &'static str> {
    let mut file = open(path, size).await?;
    let mut md5 = Md5::new();
    let mut sha1 = Sha1::new();
    let mut states = Vec::new();
    let mut chunks = Vec::new();
    let mut buffer = vec![0; CHUNK];
    let mut remaining = size;
    while remaining != 0 {
        let chunk = &mut buffer[..remaining.min(CHUNK as u64) as usize];
        file.read_exact(chunk).await.map_err(|_| FILE_CHANGED)?;
        remaining -= chunk.len() as u64;
        chunks.push(Sha1::digest(&*chunk).into());
        md5.update(&*chunk);
        sha1.update(&*chunk);
        if remaining != 0 {
            // RustCrypto 的 SHA-1 核心序列化前 20 字节即未填充的小端状态；仅在整 MiB 边界读取。
            let (core, _) = sha1.clone().decompose();
            let state = core.serialize();
            states.push(state[..20].try_into().expect("SHA-1 状态为 20 字节"));
        }
    }
    let sha1: [u8; 20] = sha1.finalize().into();
    if size > 0 {
        states.push(sha1);
    }
    Ok(Source {
        size,
        md5: hex::encode(md5.finalize()),
        sha1: hex::encode(sha1),
        states,
        chunks,
    })
}

/// 受限于官方端点的分片上传器；不跟随重定向，也不自动重试提交。
pub struct Uploader {
    http: Client,
    url: Url,
}

impl Uploader {
    /// 创建使用 QQ 官方分片端点的上传器。
    pub fn new() -> Result<Self, &'static str> {
        Self::for_url(Url::parse(ENDPOINT).expect("官方固定 HTTPS 上传地址"))
    }

    fn for_url(url: Url) -> Result<Self, &'static str> {
        let http = Client::builder()
            .timeout(Duration::from_secs(120))
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| "无法建立 QQ 直传客户端")?;
        Ok(Self { http, url })
    }

    #[cfg(test)]
    pub fn simulated(url: Url) -> Self {
        Self::for_url(url).unwrap()
    }

    /// 读取并提交文件的每个分片，`progress` 接收已上传字节数。
    pub async fn put(
        &self,
        path: &Path,
        source: &Source,
        ukey: &str,
        appid: u32,
        expiry: Option<i64>,
        mut progress: impl FnMut(u64),
    ) -> Result<(), &'static str> {
        let mut file = open(path, source.size).await?;
        let mut buffer = vec![0; CHUNK];
        let mut offset = 0;
        for digest in &source.chunks {
            let chunk = &mut buffer[..(source.size - offset).min(CHUNK as u64) as usize];
            file.read_exact(chunk).await.map_err(|_| FILE_CHANGED)?;
            let actual: [u8; 20] = Sha1::digest(&*chunk).into();
            if &actual != digest {
                return Err(FILE_CHANGED);
            }
            let body = encode_slice(offset, chunk, digest, &source.states, ukey, appid);
            self.send(body, expiry).await?;
            offset += chunk.len() as u64;
            progress(offset);
        }
        Ok(())
    }

    async fn send(&self, body: Vec<u8>, expiry: Option<i64>) -> Result<(), &'static str> {
        let body = axum::body::Bytes::from(body);
        let mut response = None;
        for attempt in 0..3 {
            if expiry.is_some_and(|time| time <= super::now()) {
                return Err("文件集已过期，未提交；请重新上传");
            }
            let reply = self
                .http
                .post(self.url.clone())
                .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
                .header(reqwest::header::ACCEPT, "*/*")
                .body(body.clone())
                .send()
                .await;
            match reply {
                Ok(reply) if reply.status().is_success() => {
                    response = Some(reply);
                    break;
                }
                Ok(reply) if reply.status().is_server_error() => {}
                Ok(reply)
                    if matches!(
                        reply.status(),
                        reqwest::StatusCode::UNAUTHORIZED
                            | reqwest::StatusCode::FORBIDDEN
                            | reqwest::StatusCode::GONE
                    ) =>
                {
                    return Err("QQ 拒绝直传凭证（可能已失效），请重新上传");
                }
                Ok(_) => return Err(INVALID_REPLY),
                Err(err) if err.is_connect() || err.is_timeout() => {}
                Err(_) => return Err("QQ 直传网络错误，请重新上传"),
            }
            if attempt < 2 {
                tokio::time::sleep(Duration::from_millis(100 << attempt)).await;
            }
        }
        let mut response = response.ok_or("QQ 直传网络暂不可用，请重新上传")?;
        let mut reply = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| INVALID_REPLY)? {
            if reply.len() + chunk.len() > CHUNK {
                return Err(INVALID_REPLY);
            }
            reply.extend_from_slice(&chunk);
        }
        if ack(&reply) != Some(true) {
            return Err(INVALID_REPLY);
        }
        Ok(())
    }
}

fn encode_slice(
    offset: u64,
    data: &[u8],
    sha1: &[u8],
    states: &[[u8; 20]],
    ukey: &str,
    appid: u32,
) -> Vec<u8> {
    let mut hashes = Vec::with_capacity(states.len() * 22);
    for state in states {
        bytes(&mut hashes, 1, state);
    }
    let mut fields = Vec::new();
    bytes(&mut fields, 1, b"");
    bytes(&mut fields, 2, ukey.as_bytes());
    integer(&mut fields, 3, offset);
    integer(&mut fields, 4, offset + data.len() as u64 - 1);
    bytes(&mut fields, 5, sha1);
    bytes(&mut fields, 6, &hashes);
    // 最后一个字段的分片直接追加到请求体，避免再复制一份大块。
    varint(&mut fields, 7 << 3 | 2);
    varint(&mut fields, data.len() as u64);
    let mut body = Vec::with_capacity(fields.len() + data.len() + 32);
    integer(&mut body, 1, 0);
    integer(&mut body, 2, u64::from(appid));
    integer(&mut body, 3, 2);
    varint(&mut body, 107 << 3 | 2);
    varint(&mut body, (fields.len() + data.len()) as u64);
    body.extend_from_slice(&fields);
    body.extend_from_slice(data);
    body
}

fn varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 128 {
        out.push(value as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
}

fn bytes(out: &mut Vec<u8>, tag: u64, value: &[u8]) {
    varint(out, tag << 3 | 2);
    varint(out, value.len() as u64);
    out.extend_from_slice(value);
}

fn integer(out: &mut Vec<u8>, tag: u64, value: u64) {
    varint(out, tag << 3);
    varint(out, value);
}

pub fn read_varint(input: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..=63).step_by(7) {
        let (&byte, tail) = input.split_first()?;
        *input = tail;
        if shift == 63 && byte > 1 {
            return None;
        }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Some(value);
        }
    }
    None
}

fn ack(mut input: &[u8]) -> Option<bool> {
    let mut status = None;
    while !input.is_empty() {
        let field = read_varint(&mut input)?;
        let tag = field >> 3;
        if tag == 0 {
            return None;
        }
        let len = match field & 7 {
            0 => {
                read_varint(&mut input)?;
                0
            }
            1 => 8,
            2 => usize::try_from(read_varint(&mut input)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (value, tail) = input.split_at_checked(len)?;
        if tag == 5 {
            if status.is_some() || field & 7 != 2 {
                return None;
            }
            status = Some(value == b"success");
        }
        input = tail;
    }
    status
}
