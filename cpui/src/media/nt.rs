//! 只接受 NT 下载地址和 Bridge 生成的经典图源；只有 NT 可按原身份刷新。

#[cfg(test)]
#[path = "tests/nt.rs"]
mod tests;

use super::Loaded;
use crate::ica::{BridgeHandle, IcaCommand};
use crate::model::MAX_IMAGE_BYTES;
use reqwest::{Client, StatusCode, Url, redirect};
use std::{
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, oneshot};

#[derive(Clone, PartialEq, Eq)]
pub struct Remote(Arc<Source>);

#[derive(PartialEq, Eq)]
struct Source {
    url: Url,
    nt: Option<NtIdentity>,
}

#[derive(PartialEq, Eq)]
struct NtIdentity {
    file: String,
    app: String,
}

// 缓存仅持有代际戳，消息被编辑、撤回或移除后不再保留 URL 和签名。
#[derive(Clone)]
pub struct Stamp(Weak<Source>);

impl Stamp {
    pub fn matches(&self, remote: &Remote) -> bool {
        self.0.ptr_eq(&Arc::downgrade(&remote.0))
    }

    pub fn expired(&self) -> bool {
        self.0.strong_count() == 0
    }
}

impl Remote {
    pub fn is_gif(&self) -> bool {
        self.0.url.path().to_ascii_lowercase().ends_with(".gif")
    }
}

// 兼容 Bridge 的全零模板和群图的数字段。原版 qqImageUrl 仅识别这三种末尾规格。
fn classic_path(raw: &str) -> bool {
    let (path, query) = raw
        .split_once('?')
        .map_or((raw, None), |(p, q)| (p, Some(q)));
    let Some((first, rest)) = path.split_once('/') else {
        return false;
    };
    let Some((middle, spec)) = rest.split_once('/') else {
        return false;
    };
    let Some((second, tail)) = middle.split_once('-') else {
        return false;
    };
    let Some((third, digest)) = tail.split_once('-') else {
        return false;
    };
    [first, second, third]
        .into_iter()
        .all(|part| (1..=20).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
        && digest.len() == 32
        && digest.bytes().all(|b| b.is_ascii_hexdigit())
        && matches!(spec, "0" | "198" | "720")
        && query.is_none_or(classic_query)
}

// 仅检查参数，不重建查询串，避免更改签名编码；经典地址没有 NT 刷新身份。
fn classic_query(query: &str) -> bool {
    let mut seen = std::collections::HashSet::new();
    query.split('&').all(|pair| {
        let Some((key, value)) = pair.split_once('=') else {
            return false;
        };
        if !seen.insert(key) || value.is_empty() {
            return false;
        }
        match key {
            "term" => value.len() <= 3 && value.bytes().all(|b| b.is_ascii_digit()),
            "is_origin" => matches!(value, "0" | "1"),
            "rkey" => {
                value.len() <= 4096
                    && urlencoding::decode(value).is_ok_and(|token| {
                        token
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.~+/=".contains(&b))
                    })
            }
            _ => false,
        }
    })
}

impl Remote {
    pub fn parse(raw: &str) -> Option<Self> {
        // 先校验原始路径，避免 URL 规范化吞掉用户信息、反斜线或相对路径段。
        if raw.len() > 8192
            || !raw.bytes().all(|b| b.is_ascii_graphic())
            || raw.contains(['\\', '#'])
        {
            return None;
        }
        if let Some(path) = raw
            .strip_prefix("https://gchat.qpic.cn/gchatpic_new/")
            .or_else(|| raw.strip_prefix("https://gchat.qpic.cn:443/gchatpic_new/"))
        {
            if !classic_path(path) {
                return None;
            }
            return Some(Self(Arc::new(Source {
                url: Url::parse(raw).ok()?,
                nt: None,
            })));
        }
        let (origin, query) = raw.split_once("/download?")?;
        if !matches!(
            origin,
            "https://multimedia.nt.qq.com.cn"
                | "https://multimedia.nt.qq.com.cn:443"
                | "https://gchat.qpic.cn"
                | "https://gchat.qpic.cn:443"
        ) {
            return None;
        }
        let url = Url::parse(raw).ok()?;
        let mut file = None;
        let mut app = None;
        let mut signed = false;
        for (name, value) in url.query_pairs() {
            match name.as_ref() {
                "fileid" if file.is_none() => file = Some(value.into_owned()),
                "appid" if app.is_none() => app = Some(value.into_owned()),
                "rkey" if !signed && !value.is_empty() => signed = true,
                "fileid" | "appid" | "rkey" => return None,
                _ => {}
            }
        }
        let file = file?;
        let app = app.unwrap_or_else(|| "1407".into());
        if file.is_empty()
            || file.len() > 2048
            || !file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-+/=".contains(&b))
            || !matches!(app.as_str(), "1406" | "1407")
            || query.split('&').any(|pair| {
                !pair.split_once('=').is_some_and(|(k, _)| {
                    !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
            })
        {
            return None;
        }
        Some(Self(Arc::new(Source {
            url,
            nt: Some(NtIdentity { file, app }),
        })))
    }

    pub fn stamp(&self) -> Stamp {
        Stamp(Arc::downgrade(&self.0))
    }

    pub async fn load(&self, handle: BridgeHandle, slot: OwnedSemaphorePermit) -> Loaded {
        if cfg!(test) {
            return Err("离线测试不访问图片服务");
        }
        let client = Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| "图片服务不可用")?;
        let bytes = self.recover(&handle, |url| download(&client, url)).await?;
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            validate(bytes)
        })
        .await
        .map_err(|_| "图片解码失败")?
    }

    async fn recover<F, Fut>(
        &self,
        handle: &BridgeHandle,
        mut fetch: F,
    ) -> Result<Vec<u8>, &'static str>
    where
        F: FnMut(Url) -> Fut,
        Fut: Future<Output = Result<Option<Vec<u8>>, &'static str>>,
    {
        if let Some(bytes) = fetch(self.0.url.clone()).await? {
            return Ok(bytes);
        }
        let identity = self.0.nt.as_ref().ok_or("图片不可用")?;
        let (result_tx, rx) = oneshot::channel();
        let failed = "图片地址刷新失败";
        handle
            .send(IcaCommand::RefreshImageUrl {
                file_id: identity.file.clone(),
                app_id: identity.app.clone(),
                result_tx,
            })
            .map_err(|_| failed)?;
        let raw = tokio::time::timeout(Duration::from_secs(13), rx)
            .await
            .map_err(|_| "图片地址刷新超时")?
            .ok()
            .and_then(Result::ok)
            .ok_or(failed)?;
        let next = Self::parse(&raw).ok_or(failed)?;
        if next.0.nt != self.0.nt || next == *self {
            return Err(failed);
        }
        fetch(next.0.url.clone()).await?.ok_or("图片仍不可用")
    }
}

fn validate(bytes: Vec<u8>) -> Loaded {
    crate::viewer::decode(&bytes).ok_or("图片损坏或尺寸过大")?;
    Ok(bytes.into())
}

// 仅可能的过期响应允许刷新一次；重定向、超限、网络错误均不自动重试。
async fn download(client: &Client, url: Url) -> Result<Option<Vec<u8>>, &'static str> {
    let failed = "图片下载失败";
    let mut response = client.get(url).send().await.map_err(|_| failed)?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::FORBIDDEN
        | StatusCode::NOT_FOUND
        | StatusCode::UNAUTHORIZED
        | StatusCode::GONE => return Ok(None),
        _ => return Err(failed),
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_IMAGE_BYTES as u64)
    {
        return Err("图片过大");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| failed)? {
        if chunk.len() > MAX_IMAGE_BYTES - body.len() {
            return Err("图片过大");
        }
        body.extend_from_slice(&chunk);
    }
    // NT 有时以 HTTP 200 返回过期 JSON。
    Ok(image::guess_format(&body).is_ok().then_some(body))
}
