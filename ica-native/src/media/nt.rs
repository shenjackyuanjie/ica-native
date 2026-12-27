//! QQ 图片网络管线：解析来源、复用 HTTP 客户端、命中二级缓存并按需刷新签名。
//!
//! QQ 专用地址、公网 HTTPS 地址和用户显式批准的第三方外链使用相互隔离的客户端与
//! DNS/重定向策略；任何任务都必须绑定账号、会话和图片槽位。下载只负责取得受限的
//! 编码字节，进入解码阶段后通过回调唤醒 UI，避免网络任务和像素解码互相串行。

#[cfg(test)]
#[path = "tests/nt.rs"]
mod tests;

use crate::ica::{BridgeHandle, IcaCommand};
use crate::media::{
    ArchiveReady, CHAT_IMAGE_BUFFER_BYTES, ChatImageLimit, LoadError, LoadPolicy, LoadScope,
    Loaded, LoadedImage, Quality, REPEAT_SEND_LIMIT, archive, cache,
    original_save::{Error as SaveError, stream},
    public_image,
    viewer::DecodeFailure,
};
use crate::model::MAX_IMAGE_BYTES;
use reqwest::{Client, StatusCode, Url, redirect};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, oneshot};

// 每个任务从 Loader 取得独立许可，下载和解码均在许可范围内并行执行。
const NT_EXPIRED_KEY_CODE: i64 = -5503007;
const NT_ERROR_BODY_LIMIT: usize = 4096;

static SECURE_CLIENT: OnceLock<Option<Client>> = OnceLock::new();
static PUBLIC_CLIENT: OnceLock<Option<Client>> = OnceLock::new();
static EXTERNAL_CLIENT: OnceLock<Option<Client>> = OnceLock::new();

fn shared_client(public: bool, external: bool) -> Result<Client, &'static str> {
    let cache = if external {
        &EXTERNAL_CLIENT
    } else if public {
        &PUBLIC_CLIENT
    } else {
        &SECURE_CLIENT
    };
    cache
        .get_or_init(|| {
            let builder = Client::builder()
                .https_only(!external)
                .no_proxy()
                .redirect(redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(4))
                .timeout(Duration::from_secs(10));
            let builder = if public {
                builder.dns_resolver(Arc::new(public_image::PublicDns))
            } else {
                builder
            };
            builder.build().ok()
        })
        .clone()
        .ok_or("图片服务不可用")
}

enum Encoded {
    Inline(Vec<u8>),
    Staged(ArchiveReady),
}

/// 一次远程图片任务的不可变上下文。
///
/// 下载、缓存命中、原图归档和解码阶段必须共享同一份账号/会话边界；用结构体传递
/// 可以避免在调用链中错配多个相邻的整数和回调参数。
pub struct LoadRequest {
    pub handle: BridgeHandle,
    pub slot: OwnedSemaphorePermit,
    pub quality: Quality,
    pub scope: LoadScope,
    pub room: i64,
    pub message: u64,
    pub file_message: Option<String>,
    pub on_decode: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Clone, Copy)]
struct CacheKeys {
    stable: cache::Key,
    legacy: Option<cache::Key>,
}

impl CacheKeys {
    fn read(self, limit: usize, quality: Quality) -> Option<Arc<[u8]>> {
        for key in std::iter::once(self.stable).chain(self.legacy) {
            if let Some(bytes) = cache::get(key, limit) {
                if let Ok(bytes) = validate(bytes, quality) {
                    if key != self.stable {
                        cache::promote(key, self.stable);
                    }
                    return Some(bytes);
                }
                cache::remove(key);
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
struct DownloadLimit {
    bytes: usize,
    exceeded: LoadError,
}

impl DownloadLimit {
    const LEGACY: Self = Self {
        bytes: MAX_IMAGE_BYTES,
        exceeded: LoadError::Legacy("图片过大"),
    };

    fn repeat(committed: u64) -> Self {
        if committed <= MAX_IMAGE_BYTES as u64 {
            Self::chat(committed)
        } else {
            Self {
                bytes: MAX_IMAGE_BYTES,
                exceeded: LoadError::Legacy(REPEAT_SEND_LIMIT),
            }
        }
    }

    fn chat(bytes: u64) -> Self {
        if bytes < CHAT_IMAGE_BUFFER_BYTES as u64 {
            Self {
                bytes: usize::try_from(bytes).unwrap(),
                exceeded: LoadError::Limit(ChatImageLimit::Configured(bytes)),
            }
        } else {
            Self {
                bytes: CHAT_IMAGE_BUFFER_BYTES,
                exceeded: LoadError::Limit(ChatImageLimit::PreviewMemory),
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Remote(Arc<Source>);

#[derive(PartialEq, Eq)]
struct Source {
    url: Url,
    nt: Option<NtIdentity>,
    pinned: bool,
    /// 仅由用户右键显式加载的第三方外链；允许其使用 HTTP，不参与刷新。
    external: bool,
    /// 默认加载的公网外链使用独立 DNS 筛选，不符合 QQ 原图流式下载规则。
    public: bool,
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

// QQ 商城表情的固定资源：只接受官方 gxh 主机下严格的前缀/摘要/raw 尺寸路径，无查询串。
fn market_face(raw: &str) -> Option<Url> {
    let path = raw.strip_prefix("https://gxh.vip.qq.com/club/item/parcel/item/")?;
    let (prefix, rest) = path.split_once('/')?;
    let (digest, file) = rest.split_once('/')?;
    let (size, ext) = file.strip_prefix("raw")?.split_once('.')?;
    if prefix.len() != 2
        || digest.len() != 32
        || !prefix.bytes().all(|b| b.is_ascii_hexdigit())
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        || !prefix.eq_ignore_ascii_case(&digest[..2])
        || !(1..=4).contains(&size.len())
        || !size.bytes().all(|b| b.is_ascii_digit())
        || size.parse::<u32>().ok().is_none_or(|n| n == 0 || n > 4096)
        || !matches!(ext.to_ascii_lowercase().as_str(), "gif" | "png" | "webp")
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.query().is_none()).then_some(url)
}

// QQ 小程序与分享卡片的固定预览图：仅接受 qq.ugcimg.cn 下 /v1 或 /fg/v1 的两段标识，无查询串。
fn ugc_image(raw: &str) -> Option<Url> {
    let path = raw.strip_prefix("https://qq.ugcimg.cn/")?;
    let path = path.strip_prefix("fg/").unwrap_or(path);
    let path = path.strip_prefix("v1/")?;
    let (token, id) = path.split_once('/')?;
    let valid = |part: &str, min: usize, max: usize| {
        (min..=max).contains(&part.len())
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    };
    if !valid(token, 16, 1024) || !valid(id, 1, 128) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.query().is_none()).then_some(url)
}

// 经镜像库统计确认的腾讯官方图片与静态资源 CDN；仅接受 HTTPS 无端口/用户信息，拒绝其他第三方域名。
fn ftn_host(host: &str) -> bool {
    host.strip_suffix("-download.ftn.qq.com")
        .is_some_and(|prefix| {
            (2..=4).contains(&prefix.len())
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn ftn_image_path(url: &Url) -> bool {
    if url.path().starts_with("/ftn_handler/") {
        return true;
    }
    if url.path() != "/" {
        return false;
    }
    // QQ 私聊文件型图片也会返回根路径的 v2 签名地址；不接受其他根路径参数。
    let (mut version, mut key) = (false, false);
    for (name, value) in url.query_pairs() {
        match name.as_ref() {
            "ver" if !version && value == "2" => version = true,
            "rkey"
                if !key
                    && (32..=512).contains(&value.len())
                    && value.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                key = true;
            }
            _ => return false,
        }
    }
    version && key
}

fn trusted_media_host(host: &str) -> bool {
    matches!(
        host,
        "q.qlogo.cn"
            | "1.url.cn"
            | "multimedia.nt.qq.com.cn"
            | "year.gamecenter.qq.com"
            | "y.qq.com"
            | "img.gamecenter.qq.com"
            | "image.qqchess.qq.com"
            | "hlddz.huanle.qq.com"
            | "static-res.qq.com"
            | "qq-ecommerce.cdn-go.cn"
            | "ctdown.moe.qq.com"
            | "tangram-1251316161.file.myqcloud.com"
            | "group-digest-pi-1251316161.file.myqcloud.com"
            | "gxh.vip.qq.com"
    ) || host == "qpic.cn"
        || host.ends_with(".qpic.cn")
        || host == "ugcimg.cn"
        || host.ends_with(".ugcimg.cn")
        || host.ends_with(".gtimg.cn")
        || host.ends_with(".gtimg.com")
        || host.ends_with(".idqqimg.com")
        || host.ends_with(".qlogo.cn")
        || host.ends_with(".photo.store.qq.com")
        || ftn_host(host)
}

/// 旧相册消息可能用 HTTP 保存地址。仅三个已验证支持 HTTPS 的官方主机可升级，
/// 原地址的路径和查询串不得被规范化；绝不退回明文请求。
fn legacy_album_url(raw: &str) -> Option<Url> {
    let rest = raw.strip_prefix("http://")?;
    let (host, tail) = rest.split_once('/')?;
    let (path, _) = tail.split_once('?')?;
    if !matches!(
        host,
        "qungz.photo.store.qq.com"
            | "photogzmaz.photo.store.qq.com"
            | "photonjmaz.photo.store.qq.com"
    ) || path.is_empty()
        || path.starts_with('/')
    {
        return None;
    }
    let url = Url::parse(&format!("https://{rest}")).ok()?;
    (url.as_str().strip_prefix("https://") == Some(rest)).then_some(url)
}

/// 旧私聊原图在同一官方主机使用 `offpic_new/数字//标识/0`；不改原地址规格。
fn legacy_private_original(raw: &str) -> bool {
    let Some((path, query)) = raw
        .strip_prefix("https://gchat.qpic.cn/offpic_new/")
        .and_then(|tail| tail.split_once('?'))
    else {
        return false;
    };
    let Some((recipient, key)) = path
        .strip_suffix("/0")
        .and_then(|path| path.split_once("//"))
    else {
        return false;
    };
    (1..=20).contains(&recipient.len())
        && recipient.bytes().all(|b| b.is_ascii_digit())
        && (1..=128).contains(&key.len())
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && query
            .split('&')
            .all(|pair| pair.starts_with("term=") || pair.starts_with("is_origin="))
        && classic_query(query)
}

fn official_image(raw: &str) -> Option<Url> {
    let url = if raw.starts_with("http://") {
        legacy_album_url(raw)?
    } else {
        Url::parse(raw).ok()?
    };
    if url.scheme() != "https"
        || url.port().is_some()
        || url.username() != ""
        || url.password().is_some()
    {
        return None;
    }
    let host = url.host_str()?;
    if host == "gchat.qpic.cn" {
        return legacy_private_original(raw).then_some(url);
    }
    if matches!(
        host,
        "qq.ugcimg.cn" | "gxh.vip.qq.com" | "multimedia.nt.qq.com.cn"
    ) || !trusted_media_host(host)
    {
        return None;
    }
    if ftn_host(host) && !ftn_image_path(&url) {
        return None;
    }
    Some(url)
}

fn url_text_valid(raw: &str) -> bool {
    raw.len() <= 8192 && raw.bytes().all(|b| b.is_ascii_graphic()) && !raw.contains(['\\', '#'])
}

/// 漫游列表没有消息图片的规格或刷新身份；只自动访问已知腾讯图源，旧 HTTP 地址升级到 HTTPS。
pub fn roaming_preview_url(raw: &str) -> Option<Url> {
    if !url_text_valid(raw) {
        return None;
    }
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !url.host_str().is_some_and(trusted_media_host)
        || url.host_str().is_some_and(ftn_host) && !ftn_image_path(&url)
    {
        return None;
    }
    url.set_scheme("https").ok()?;
    Some(url)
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
            "vuin" | "is_origin" => value.len() <= 20 && value.bytes().all(|b| b.is_ascii_digit()),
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
    pub fn demo(id: &str) -> Self {
        Self(Arc::new(Source {
            url: Url::parse(&format!("ica-demo-image:{id}")).expect("固定的演示图源"),
            nt: None,
            pinned: true,
            external: false,
            public: false,
        }))
    }

    pub fn demo_id(&self) -> Option<&str> {
        (self.0.url.scheme() == "ica-demo-image").then(|| self.0.url.path())
    }

    /// 只读源地址：查看器与相册据此提供「复制图片链接」，不暴露签名与刷新细节。
    pub fn source_url(&self) -> &str {
        self.0.url.as_str()
    }

    /// 仅由用户右键并经二次确认后手动加载的任意 HTTP(S) 外链；不受自动来源白名单限制。
    pub fn parse_external(raw: &str) -> Option<Self> {
        if !url_text_valid(raw) {
            return None;
        }
        let url = Url::parse(raw).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        Some(Self(Arc::new(Source {
            url,
            nt: None,
            pinned: true,
            external: true,
            public: false,
        })))
    }

    pub fn parse(raw: &str) -> Option<Self> {
        // 旧相册 /psc 链接的片段属于浏览器，不发送给图片服务器。其他来源仍拒绝片段。
        let raw = if raw.len() <= 8192
            && let Some((base, fragment)) = raw.split_once('#')
            && base.starts_with("https://m.qpic.cn/psc?")
            && url_text_valid(fragment)
        {
            base
        } else {
            raw
        };
        // 先校验原始路径，避免 URL 规范化吞掉用户信息、反斜线或相对路径段。
        if !url_text_valid(raw) {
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
                pinned: false,
                external: false,
                public: false,
            })));
        }
        if let Some(url) = market_face(raw) {
            return Some(Self(Arc::new(Source {
                url,
                nt: None,
                pinned: true,
                external: false,
                public: false,
            })));
        }
        if let Some(url) = ugc_image(raw) {
            return Some(Self(Arc::new(Source {
                url,
                nt: None,
                pinned: true,
                external: false,
                public: false,
            })));
        }
        if let Some(url) = official_image(raw) {
            return Some(Self(Arc::new(Source {
                url,
                nt: None,
                pinned: true,
                external: false,
                public: false,
            })));
        }
        // 对已知官方域名，不能用公网兜底绕过路径、签名和规格校验。
        if Url::parse(raw).ok()?.host_str().is_some_and(|host| {
            !trusted_media_host(host.trim_end_matches('.'))
                || matches!(host, "mmbiz.qpic.cn" | "mmbiz.qlogo.cn") && raw.starts_with("http://")
        }) {
            return Some(Self(Arc::new(Source {
                url: public_image::parse(raw)?,
                nt: None,
                pinned: true,
                external: false,
                public: true,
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
            pinned: false,
            external: false,
            public: false,
        })))
    }

    pub fn stamp(&self) -> Stamp {
        Stamp(Arc::downgrade(&self.0))
    }

    // 仅在已验证的 URL 上切换规格，签名及其他参数逐字保留，不经过表单重编码。
    fn url(&self, quality: Quality) -> Url {
        if self.0.pinned {
            return self.0.url.clone();
        }
        let spec = match quality {
            Quality::Preview => "720",
            Quality::Original => "0",
        };
        let mut url = self.0.url.clone();
        if self.0.nt.is_none() {
            let (prefix, _) = self.0.url.path().rsplit_once('/').unwrap();
            url.set_path(&format!("{prefix}/{spec}"));
        } else {
            let mut query = String::new();
            let mut replaced = false;
            for pair in self.0.url.query().unwrap().split('&') {
                if pair
                    .split_once('=')
                    .is_some_and(|(k, _)| k.eq_ignore_ascii_case("spec"))
                {
                    if !replaced {
                        query.push_str("spec=");
                        query.push_str(spec);
                        query.push('&');
                        replaced = true;
                    }
                } else {
                    query.push_str(pair);
                    query.push('&');
                }
            }
            if replaced {
                query.pop();
            } else {
                query.push_str("spec=");
                query.push_str(spec);
            }
            url.set_query(Some(&query));
        }
        url
    }

    fn cache_keys(&self, account: i64, room: i64, quality: Quality) -> CacheKeys {
        let mut digest = Sha256::new();
        digest.update(account.to_le_bytes());
        digest.update(room.to_le_bytes());
        digest.update([u8::from(quality == Quality::Original)]);
        let mut legacy = digest.clone();
        legacy.update(self.url(quality).as_str());
        let legacy = cache::Key::from(legacy.finalize());
        if let Some(nt) = &self.0.nt {
            // 访问凭据和 CDN 可更新，文件身份以及账号、会话和规格隔离保持不变。
            digest.update(b"\0nt-image\0");
            digest.update(nt.app.as_bytes());
            digest.update(b"\0");
            digest.update(nt.file.as_bytes());
            CacheKeys {
                stable: digest.finalize().into(),
                legacy: Some(legacy),
            }
        } else {
            CacheKeys {
                stable: legacy,
                legacy: None,
            }
        }
    }

    pub async fn load(&self, request: LoadRequest) -> Loaded {
        let LoadRequest {
            handle,
            slot,
            quality,
            scope,
            room,
            message,
            file_message,
            on_decode,
        } = request;
        let file_message = file_message.as_deref();
        if cfg!(test) {
            return Err("离线测试不访问图片服务".into());
        }
        let manual = matches!(scope.policy, LoadPolicy::ForcePreview);
        if manual && (scope.owner.is_none() || !self.stream_save_allowed()) {
            return Err(LoadError::Unavailable);
        }
        let chat_limit = match scope.policy {
            LoadPolicy::Chat { limit, .. } if !self.0.external => Some(limit),
            _ => None,
        };
        let limit = match scope.policy {
            LoadPolicy::Repeat { limit } => DownloadLimit::repeat(limit),
            _ => chat_limit.map_or(DownloadLimit::LEGACY, DownloadLimit::chat),
        };
        let keys = scope.owner.filter(|_| !self.0.external).map(|account| {
            (
                self.cache_keys(account, room, Quality::Original),
                self.cache_keys(account, room, Quality::Preview),
            )
        });
        if let Some((original, preview)) = keys {
            let on_decode = Arc::clone(&on_decode);
            let hit = tokio::task::spawn_blocking(move || {
                let mut candidates = [(original, Quality::Original), (preview, Quality::Preview)];
                if chat_limit.is_some() && quality == Quality::Preview {
                    candidates.swap(0, 1);
                }
                for (key, actual) in candidates {
                    if quality == Quality::Original && actual != quality {
                        continue;
                    }
                    if let Some(bytes) = key.read(limit.bytes, actual) {
                        on_decode();
                        return Some((bytes, actual));
                    }
                }
                None
            })
            .await
            .ok()
            .flatten();
            if let Some(hit) = hit {
                return Ok(LoadedImage::Inline(hit.0, hit.1));
            }
        }
        let archive_scope = scope
            .owner
            .zip(scope.policy.archive_limit())
            .filter(|_| !self.0.external && !self.0.public);
        // 用户主动缓存过的原图不因关闭自动归档或正常下载限额较低而重新请求。
        if (manual || chat_limit.is_some())
            && let Some(uid) = scope.owner
            && let Some(directory) = archive::folder()
        {
            let key = self.archive_key(uid, room);
            let lookup_limit = crate::media::large_preview::MAX_BYTES.max(chat_limit.unwrap_or(0));
            let hit =
                tokio::task::spawn_blocking(move || archive::find(&directory, &key, lookup_limit))
                    .await
                    .ok()
                    .flatten();
            if let Some(path) = hit {
                on_decode();
                let hit = tokio::task::spawn_blocking(move || {
                    let _slot = slot;
                    cached_archive(&path, lookup_limit)
                })
                .await
                .map_err(|_| "图片解码失败")?;
                return hit.ok_or(LoadError::Unavailable);
            }
        }
        let host = self.host().to_owned();
        // 复用按来源类型隔离的客户端，保留连接池；每张图重新 build Client 会丢失
        // keep-alive/TLS 会话，表面上虽是并行任务，实际会被重复握手拖慢。
        let client = shared_client(self.0.public, self.0.external).inspect_err(|error| {
            tracing::error!(host = %host, %error, "图片 HTTP 客户端初始化失败");
        })?;
        let (encoded, actual) = self
            .recover_with_file(&handle, quality, file_message, |url, actual| {
                let client = &client;
                async move {
                    if actual == Quality::Original
                        && let Some((uid, limit)) = archive_scope
                    {
                        return self
                            .load_for_archive(client, url, uid, room, limit, manual)
                            .await;
                    }
                    Ok(download_limited(client, url, limit, actual)
                        .await?
                        .map(Encoded::Inline))
                }
            })
            .await
            .inspect_err(|error| {
                if matches!(error, LoadError::ArchiveFailed) {
                    return;
                }
                if matches!(
                    error,
                    LoadError::Limit(_)
                        | LoadError::SizedLimit(_, _)
                        | LoadError::Legacy(REPEAT_SEND_LIMIT)
                ) {
                    tracing::debug!(quality = ?quality, reason = ?error, "图片超出加载或发送限额");
                    return;
                }
                tracing::warn!(
                    host = %host,
                    quality = ?quality,
                    external = self.0.external,
                    pinned = self.0.pinned,
                    error = ?error,
                    "图片加载失败"
                );
            })?;
        let decode_limit = chat_limit.unwrap_or(MAX_IMAGE_BYTES as u64);
        on_decode();
        // 预览网络响应到位后立即交给 UI 缩略图缓存，仿照浏览器的图片管线：
        // 下载任务不等待后台校验/解码，像素解码由显示端按实际尺寸完成。
        if actual == Quality::Preview
            && let Encoded::Inline(bytes) = encoded
        {
            let data: Arc<[u8]> = bytes.into();
            if let Some((_, preview)) = keys {
                // 预览字节已经可以交给 UI，磁盘缓存只作为后台的二级加速，写入失败也不影响本次显示。
                cache::put_background(
                    preview.stable,
                    Arc::clone(&data),
                    cache::Meta {
                        account: scope.owner,
                        room: Some(room),
                        message: Some(message),
                        source: Some(host.clone()),
                        ..Default::default()
                    },
                );
            }
            return Ok(LoadedImage::Inline(data, Quality::Preview));
        }
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let bytes = match encoded {
                Encoded::Inline(bytes) => bytes,
                Encoded::Staged(staged) => {
                    if !manual
                        && staged.staged.bytes <= archive::LARGE_BYTES
                        && let Some(bytes) =
                            archive::read_bounded(staged.staged.path(), decode_limit)
                        && let Ok(bytes) = validate(bytes, Quality::Original)
                    {
                        if let Some((original, _)) = keys {
                            cache::put_background(
                                original.stable,
                                Arc::clone(&bytes),
                                cache::Meta {
                                    account: scope.owner,
                                    room: Some(room),
                                    message: Some(message),
                                    source: Some(host.clone()),
                                    ..Default::default()
                                },
                            );
                        }
                        return Ok(LoadedImage::Inline(bytes, Quality::Original));
                    }
                    let path = staged.staged.path();
                    let preview = if manual {
                        crate::media::large_preview::decode(path, staged.staged.extension())
                    } else {
                        archive::preview(path, decode_limit)
                    };
                    return Ok(LoadedImage::Archived {
                        original_size: staged.staged.bytes,
                        preview,
                        staged: Some(staged),
                    });
                }
            };
            let bytes_len = bytes.len();
            let format = image::guess_format(&bytes).ok();
            match validate(bytes, actual) {
                Ok(data) => {
                    if let Some((original, preview)) = keys {
                        cache::put_background(
                            if actual == Quality::Original {
                                original.stable
                            } else {
                                preview.stable
                            },
                            Arc::clone(&data),
                            cache::Meta {
                                account: scope.owner,
                                room: Some(room),
                                message: Some(message),
                                source: Some(host.clone()),
                                ..Default::default()
                            },
                        );
                    }
                    Ok(LoadedImage::Inline(data, actual))
                }
                Err(error) => {
                    tracing::warn!(
                        host = %host,
                        bytes = bytes_len,
                        quality = ?actual,
                        format = ?format,
                        reason = ?error,
                        "图片校验失败"
                    );
                    Err(validation_error(
                        error,
                        scope.policy,
                        actual,
                        bytes_len as u64,
                    ))
                }
            }
        })
        .await
        .map_err(|error| {
            tracing::warn!(host = %self.host(), error = %error, "图片解码任务失败");
            "图片解码失败"
        })?
    }

    async fn load_for_archive(
        &self,
        client: &Client,
        url: Url,
        uid: i64,
        room: i64,
        limit: u64,
        manual: bool,
    ) -> Result<Option<Encoded>, LoadError> {
        let key = self.archive_key(uid, room);
        let Some(directory) = archive::folder() else {
            if manual {
                return Err(LoadError::ArchiveFailed);
            }
            return Ok(download_limited(
                client,
                url,
                DownloadLimit::chat(limit),
                Quality::Original,
            )
            .await?
            .map(Encoded::Inline));
        };
        let Some(response) = image_response(client, url).await? else {
            return Ok(None);
        };
        let declared = response.content_length();
        if let Some(len) = declared.filter(|&len| len > limit) {
            return Err(LoadError::SizedLimit(
                ChatImageLimit::Configured(limit),
                len,
            ));
        }
        // 小响应不写临时档；未知长度和大响应才进入流式路径。
        if !manual && declared.is_some_and(|len| len <= archive::LARGE_BYTES) {
            return Ok(
                download_body(response, DownloadLimit::chat(limit), Quality::Original)
                    .await?
                    .map(Encoded::Inline),
            );
        }
        let budget = declared.unwrap_or(limit);
        let guard = match archive::Guard::acquire(directory).await {
            Ok(guard) => guard,
            Err(error) => {
                error.log();
                if manual {
                    return Err(LoadError::ArchiveFailed);
                }
                return archive_fallback(response, limit).await;
            }
        };
        let guard =
            tokio::task::spawn_blocking(move || archive::reserve(&guard, budget).map(|()| guard))
                .await;
        let guard = match guard {
            Ok(Ok(guard)) => guard,
            Ok(Err(error)) => {
                error.log();
                if manual {
                    return Err(LoadError::ArchiveFailed);
                }
                return archive_fallback(response, limit).await;
            }
            Err(_) => {
                archive::Failure::Worker.log();
                if manual {
                    return Err(LoadError::ArchiveFailed);
                }
                return archive_fallback(response, limit).await;
            }
        };
        let staged = stream::stage(response, &guard.directory, budget)
            .await
            .map_err(|error| match error {
                SaveError::Limit => LoadError::Limit(ChatImageLimit::Configured(limit)),
                SaveError::Disk => {
                    tracing::warn!(
                        stage = "写入临时文件",
                        reason = "磁盘操作失败",
                        "大图原图缓存失败"
                    );
                    LoadError::ArchiveFailed
                }
                SaveError::Network | SaveError::Unavailable => LoadError::DownloadFailed,
            })?;
        Ok(staged.map(|staged| {
            Encoded::Staged(ArchiveReady {
                key,
                uid,
                manual,
                staged,
                guard,
            })
        }))
    }

    pub fn archive_key(&self, uid: i64, room: i64) -> String {
        archive::key(uid, room, self.url(Quality::Original).as_str())
    }

    pub fn stream_save_allowed(&self) -> bool {
        !self.0.external && !self.0.public && self.demo_id().is_none()
    }

    pub fn is_ftn_signed_file(&self) -> bool {
        !self.0.external
            && ftn_host(self.host())
            && self.0.url.path() == "/"
            && ftn_image_path(&self.0.url)
    }

    fn host(&self) -> &str {
        self.0.url.host_str().unwrap_or("unknown")
    }

    pub async fn recover<T, F, Fut>(
        &self,
        handle: &BridgeHandle,
        quality: Quality,
        fetch: F,
    ) -> Result<(T, Quality), LoadError>
    where
        F: FnMut(Url, Quality) -> Fut,
        Fut: Future<Output = Result<Option<T>, LoadError>>,
    {
        self.recover_with_file(handle, quality, None, fetch).await
    }

    async fn recover_with_file<T, F, Fut>(
        &self,
        handle: &BridgeHandle,
        quality: Quality,
        file_message: Option<&str>,
        mut fetch: F,
    ) -> Result<(T, Quality), LoadError>
    where
        F: FnMut(Url, Quality) -> Fut,
        Fut: Future<Output = Result<Option<T>, LoadError>>,
    {
        if self.demo_id().is_some() {
            return Err(LoadError::Unavailable);
        }
        // 规格不可用时试旧原图；已确认凭据失效时直接刷新，不拿同一个凭据再试旧原图。
        // 超限、重定向或传输失败仍直接返回。
        // QQ 商城表情是固定的原始地址，不套用预览/原图规格，也不能刷新成其他资源。
        if self.0.pinned {
            if let Some(bytes) = fetch(self.0.url.clone(), Quality::Original).await? {
                return Ok((bytes, Quality::Original));
            }
            if let Some(message_id) = file_message.filter(|_| self.is_ftn_signed_file()) {
                let next = self.refresh_ftn_url(handle, message_id).await?;
                return fetch(next, Quality::Original)
                    .await?
                    .map(|bytes| (bytes, Quality::Original))
                    .ok_or(LoadError::RefreshedUnavailable);
            }
            tracing::warn!(host = %self.host(), "固定图源没有可用文件");
            return Err(LoadError::Unavailable);
        }
        let original = self.url(Quality::Original);
        let expired = quality == Quality::Preview
            && match fetch(self.url(Quality::Preview), Quality::Preview).await {
                Ok(Some(bytes)) => return Ok((bytes, Quality::Preview)),
                Ok(None) => false,
                Err(LoadError::ExpiredImageKey) => true,
                Err(error) => return Err(error),
            };
        if !expired {
            match fetch(original.clone(), Quality::Original).await {
                Ok(Some(bytes)) => return Ok((bytes, Quality::Original)),
                Ok(None) | Err(LoadError::ExpiredImageKey) => {}
                Err(error) => return Err(error),
            }
        }
        let identity = self.0.nt.as_ref().ok_or_else(|| {
            tracing::warn!(host = %self.host(), external = self.0.external, "图片缺少可刷新身份");
            LoadError::Unavailable
        })?;
        let (result_tx, rx) = oneshot::channel();
        let failed = LoadError::RefreshFailed;
        handle
            .send(IcaCommand::RefreshImageUrl {
                file_id: identity.file.clone(),
                app_id: identity.app.clone(),
                result_tx,
            })
            .map_err(|error| {
                tracing::warn!(host = %self.host(), error = %error, "请求图片地址刷新失败");
                failed
            })?;
        let raw = tokio::time::timeout(Duration::from_secs(13), rx)
            .await
            .map_err(|_| {
                tracing::warn!(host = %self.host(), "图片地址刷新超时");
                LoadError::RefreshTimeout
            })?
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| {
                tracing::warn!(host = %self.host(), "图片地址刷新未返回有效结果");
                failed
            })?;
        let next = Self::parse(&raw).ok_or_else(|| {
            tracing::warn!(host = %self.host(), "图片地址刷新响应无法解析");
            failed
        })?;
        if next.0.nt != self.0.nt || next.url(Quality::Original) == original {
            tracing::warn!(host = %self.host(), "图片地址刷新未获得新地址");
            return Err(failed);
        }
        // Electron 刷新后仍按原本需要的规格显示；能取缩略图时不下原图。
        if quality == Quality::Preview {
            match fetch(next.url(quality), quality).await {
                Ok(Some(bytes)) => return Ok((bytes, quality)),
                Ok(None) => {}
                Err(LoadError::ExpiredImageKey) => return Err(LoadError::RefreshedUnavailable),
                Err(error) => return Err(error),
            }
        }
        match fetch(next.url(Quality::Original), Quality::Original).await {
            Ok(Some(bytes)) => Ok((bytes, Quality::Original)),
            Ok(None) | Err(LoadError::ExpiredImageKey) => {
                tracing::warn!(host = %self.host(), "刷新后的图片地址仍不可用");
                Err(LoadError::RefreshedUnavailable)
            }
            Err(error) => Err(error),
        }
    }

    async fn refresh_ftn_url(&self, handle: &BridgeHandle, id: &str) -> Result<Url, LoadError> {
        let (result_tx, rx) = oneshot::channel();
        handle
            .send(IcaCommand::RefreshMessageFileUrl {
                message_id: id.to_owned(),
                result_tx,
            })
            .map_err(|_| LoadError::RefreshFailed)?;
        let raw = tokio::time::timeout(Duration::from_secs(13), rx)
            .await
            .map_err(|_| LoadError::RefreshTimeout)?
            .ok()
            .and_then(Result::ok)
            .ok_or(LoadError::RefreshFailed)?;
        let next = Self::parse(&raw)
            .filter(|next| ftn_host(next.host()) && next.0.url != self.0.url)
            .ok_or(LoadError::RefreshFailed)?;
        Ok(next.0.url.clone())
    }
}

async fn archive_fallback(
    response: reqwest::Response,
    committed: u64,
) -> Result<Option<Encoded>, LoadError> {
    // 归档暂不可用不代表原图永远无法加载；内存预算仍不放开，用户可重试或显式另存。
    let mut limit = DownloadLimit::chat(committed);
    if limit.bytes as u64 == committed {
        limit.exceeded = LoadError::Limit(ChatImageLimit::Configured(committed));
    } else if limit.exceeded == LoadError::Limit(ChatImageLimit::PreviewMemory) {
        limit.exceeded = LoadError::ArchiveFailed;
    }
    Ok(download_body(response, limit, Quality::Original)
        .await?
        .map(Encoded::Inline))
}

fn cached_archive(path: &std::path::Path, limit: u64) -> Option<LoadedImage> {
    let meta = path.symlink_metadata().ok()?;
    let original_size = meta.len();
    if !meta.is_file() || !(1..=limit).contains(&original_size) {
        return None;
    }
    let preview = crate::media::large_preview::decode(path, path.extension()?.to_str()?);
    Some(LoadedImage::Archived {
        original_size,
        preview,
        staged: None,
    })
}

fn validate(bytes: Vec<u8>, quality: Quality) -> Result<Arc<[u8]>, DecodeFailure> {
    if quality == Quality::Original {
        crate::media::viewer::decode_checked(&bytes)?;
    }
    Ok(bytes.into())
}

fn validation_error(
    error: DecodeFailure,
    policy: LoadPolicy,
    quality: Quality,
    bytes: u64,
) -> LoadError {
    match error {
        // NT 内联响应已通过文件字节上限，剩余的预算拒绝来自解码。
        DecodeFailure::Budget if matches!(policy, LoadPolicy::Chat { .. }) => match quality {
            Quality::Original => LoadError::SizedLimit(ChatImageLimit::DecodeBudget, bytes),
            Quality::Preview => LoadError::Limit(ChatImageLimit::DecodeBudget),
        },
        DecodeFailure::Budget => "图片的像素尺寸或解码内存超出上限".into(),
        DecodeFailure::Unsupported => "不支持此图片格式".into(),
        DecodeFailure::Invalid => "图片无法解码，数据可能不完整或已损坏".into(),
    }
}

// 仅可能的过期响应允许刷新一次；重定向、超限、网络错误均不自动重试。
pub async fn download(client: &Client, url: Url) -> Result<Option<Vec<u8>>, &'static str> {
    download_limited(client, url, DownloadLimit::LEGACY, Quality::Original)
        .await
        .map_err(|error| error.message().unwrap_or("图片过大"))
}

async fn download_limited(
    client: &Client,
    url: Url,
    limit: DownloadLimit,
    quality: Quality,
) -> Result<Option<Vec<u8>>, LoadError> {
    let Some(response) = image_response(client, url).await? else {
        return Ok(None);
    };
    download_body(response, limit, quality).await
}

async fn download_body(
    mut response: reqwest::Response,
    limit: DownloadLimit,
    quality: Quality,
) -> Result<Option<Vec<u8>>, LoadError> {
    let host = response.url().host_str().unwrap_or("unknown").to_owned();
    if let Some(bytes) = response
        .content_length()
        .filter(|&n| n > limit.bytes as u64)
    {
        tracing::debug!(
            host = %host,
            bytes,
            limit = limit.bytes,
            "图片响应超过大小限制"
        );
        return Err(match limit.exceeded {
            LoadError::Limit(reason) if quality == Quality::Original => {
                LoadError::SizedLimit(reason, bytes)
            }
            error => error,
        });
    }
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if chunk.len() > limit.bytes - body.len() {
                    tracing::debug!(
                        host = %host,
                        bytes = body.len(),
                        limit = limit.bytes,
                        "图片下载数据超过大小限制"
                    );
                    return Err(limit.exceeded);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(
                    host = %host,
                    bytes = body.len(),
                    error = %crate::app::logging::request_error(error),
                    "图片下载中断"
                );
                return Err(LoadError::DownloadFailed);
            }
        }
    }
    // NT 有时以 HTTP 200 返回过期 JSON。
    if image::guess_format(&body).is_ok() {
        Ok(Some(body))
    } else {
        tracing::debug!(host = %host, bytes = body.len(), "图片响应不是有效图像");
        Ok(None)
    }
}

/// 预览和原图另存使用同样的 HTTP 状态规则，不接受重定向。
pub async fn image_response(
    client: &Client,
    url: Url,
) -> Result<Option<reqwest::Response>, LoadError> {
    let host = url.host_str().unwrap_or("unknown").to_owned();
    let response = match client.get(url).send().await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(
                host = %host,
                error = %crate::app::logging::request_error(error),
                "图片下载请求失败"
            );
            return Err(LoadError::DownloadFailed);
        }
    };
    let nt = response.status() == StatusCode::BAD_REQUEST
        && Remote::parse(response.url().as_str()).is_some_and(|remote| remote.0.nt.is_some());
    check_image_response(response, nt).await
}

async fn check_image_response(
    mut response: reqwest::Response,
    nt: bool,
) -> Result<Option<reqwest::Response>, LoadError> {
    let status = response.status();
    let host = response.url().host_str().unwrap_or("unknown").to_owned();
    if status == StatusCode::BAD_REQUEST && nt && nt_key_expired(&mut response).await {
        tracing::debug!(%host, "QQ NT 图片链接已过期");
        return Err(LoadError::ExpiredImageKey);
    }
    match status {
        StatusCode::OK => {}
        StatusCode::FORBIDDEN
        | StatusCode::NOT_FOUND
        | StatusCode::UNAUTHORIZED
        | StatusCode::GONE => {
            if ftn_host(&host) {
                tracing::info!(host = %host, status = status.as_u16(), "腾讯文件链接不可用");
            } else {
                tracing::debug!(host = %host, status = status.as_u16(), "图片源暂无该规格");
            }
            return Ok(None);
        }
        _ => {
            tracing::warn!(host = %host, status = status.as_u16(), "图片下载返回异常状态");
            return Err(LoadError::DownloadFailed);
        }
    }
    Ok(Some(response))
}

async fn nt_key_expired(response: &mut reqwest::Response) -> bool {
    if response
        .content_length()
        .is_some_and(|len| len > NT_ERROR_BODY_LIMIT as u64)
    {
        return false;
    }
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= NT_ERROR_BODY_LIMIT - body.len() => {
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            _ => return false,
        }
    }
    serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|value| value.get("retcode")?.as_i64())
        == Some(NT_EXPIRED_KEY_CODE)
}
