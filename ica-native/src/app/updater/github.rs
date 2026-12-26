//! 固定官方 GitHub 发布源；网络数据只负责选版本与核对附件。

#[cfg(test)]
mod tests;

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use reqwest::header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_RANGE, RANGE};
use reqwest::{Client, Response, StatusCode, Url, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::{NamedTempFile, TempPath};

use super::platform::{self, Platform};

const API: &str = "https://api.github.com/repos/shenjackyuanjie/ica-native/releases?per_page=50";
const NIGHTLY_API: &str =
    "https://api.github.com/repos/shenjackyuanjie/ica-native/releases/tags/nightly";
pub const RELEASES: &str = "https://github.com/shenjackyuanjie/ica-native/releases";
const MAX_FEED: usize = 8 * 1024 * 1024;
const MAX_BINARY: u64 = 128 * 1024 * 1024;

#[derive(Clone)]
pub struct Available {
    pub version: Version,
    pub package: Option<Package>,
    pub installable: bool,
}

#[derive(Clone)]
pub struct Package {
    url: Url,
    pub size: u64,
    digest: [u8; 32],
    platform: Platform,
}

pub struct Downloaded {
    pub version: Version,
    pub target: PathBuf,
    pub staged: TempPath,
    package: Package,
}

impl Downloaded {
    pub fn recheck(&self) -> Result<(), &'static str> {
        let file = File::open(&self.staged).map_err(|_| "无法读取已下载的更新")?;
        if !matches_digest(file, &self.package).map_err(|_| "重新校验下载失败")? {
            return Err("已下载文件发生变化，请重新下载");
        }
        Ok(())
    }
}

fn matches_digest(file: impl Read, package: &Package) -> io::Result<bool> {
    let mut hash = Sha256::new();
    let mut file = file.take(package.size + 1);
    let mut n = 0;
    let mut buffer = [0; 8192];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        n += read as u64;
        hash.update(&buffer[..read]);
    }
    Ok(n == package.size && hash.finalize()[..] == package.digest)
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
    published_at: Option<String>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    state: String,
}

fn pick(releases: Vec<Release>, current: &Version, platform: Platform) -> Option<Available> {
    let (version, release) = releases
        .into_iter()
        .filter_map(|release| {
            let version = Version::parse(
                release
                    .tag_name
                    .strip_prefix('v')
                    .unwrap_or(&release.tag_name),
            )
            .ok()?;
            if release.draft
                || version.cmp_precedence(current).is_le()
                || (current.pre.is_empty() && (release.prerelease || !version.pre.is_empty()))
            {
                return None;
            }
            Some((version, release))
        })
        .max_by(|(a, _), (b, _)| a.cmp_precedence(b))?;
    let package = package(&version, &release, platform);
    Some(Available {
        version,
        package,
        installable: false,
    })
}

fn package(version: &Version, release: &Release, platform: Platform) -> Option<Package> {
    package_named(release, platform, &platform.asset_name(version))
}

fn package_named(release: &Release, platform: Platform, name: &str) -> Option<Package> {
    let mut matches = release.assets.iter().filter(|asset| asset.name == name);
    let asset = matches.next()?;
    if matches.next().is_some()
        || asset.state != "uploaded"
        || !(64..=MAX_BINARY).contains(&asset.size)
    {
        return None;
    }
    let mut digest = [0; 32];
    hex::decode_to_slice(
        asset.digest.as_deref()?.strip_prefix("sha256:")?,
        &mut digest,
    )
    .ok()?;
    let mut url = Url::parse(RELEASES).ok()?;
    url.path_segments_mut()
        .ok()?
        .extend(["download", &release.tag_name, &name]);
    Some(Package {
        url,
        size: asset.size,
        digest,
        platform,
    })
}

async fn response_bytes(url: &str) -> Result<Vec<u8>, &'static str> {
    let mut response = client(Duration::from_secs(20))?
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| "无法连接 GitHub")?;
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            403 | 429 => "GitHub 请求受限，请稍后再试",
            404 => "GitHub 未找到 nightly 发布",
            _ => "GitHub 未能返回发布列表",
        });
    }
    let mut bytes = Vec::new();
    while let Some(block) = chunk(&mut response).await? {
        let block = block.as_ref();
        if bytes.len() + block.len() > MAX_FEED {
            return Err("GitHub 发布列表过大");
        }
        bytes.extend_from_slice(block);
    }
    Ok(bytes)
}

fn client(timeout: Duration) -> Result<Client, &'static str> {
    Client::builder()
        .https_only(true)
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_deflate()
        .user_agent(concat!("ica-native-updater/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .redirect(Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 5
                && url.scheme() == "https"
                && url.port().is_none()
                && url.username().is_empty()
                && url.password().is_none()
                && matches!(
                    url.host_str(),
                    Some(
                        "api.github.com"
                            | "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.error("GitHub 更新跳转超出允许范围")
            }
        }))
        .build()
        .map_err(|_| "无法初始化更新请求")
}

async fn chunk(response: &mut Response) -> Result<Option<impl AsRef<[u8]>>, &'static str> {
    response.chunk().await.map_err(|_| "从 GitHub 读取数据失败")
}

pub async fn check() -> Result<Option<Available>, &'static str> {
    let platform = Platform::current().ok_or("当前平台不支持应用内更新")?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| "当前版本号无效")?;
    let bytes = response_bytes(API).await?;
    let releases = serde_json::from_slice(&bytes).map_err(|_| "GitHub 发布列表格式不受支持")?;
    Ok(pick(releases, &current, platform).map(|mut item| {
        item.installable = std::env::current_exe().is_ok_and(|path| platform::installable(&path));
        item
    }))
}

/// Nightly 使用固定的 rolling release；构建时通过 ICA_NIGHTLY_DATE 记录本地版本日期。
pub async fn check_nightly() -> Result<Option<Available>, &'static str> {
    let platform = Platform::current().ok_or("当前平台不支持应用内更新")?;
    let bytes = response_bytes(NIGHTLY_API).await?;
    let release: Release =
        serde_json::from_slice(&bytes).map_err(|_| "GitHub nightly 发布格式不受支持")?;
    let published = release
        .published_at
        .as_deref()
        .and_then(|value| value.get(..10))
        .ok_or("nightly 发布缺少日期")?
        .replace('-', "");
    if option_env!("ICA_NIGHTLY_DATE").is_some_and(|current| current >= published.as_str()) {
        return Ok(None);
    }
    let version = Version::parse(&format!("0.0.0-nightly.{published}"))
        .map_err(|_| "nightly 版本日期无效")?;
    let package = package_named(&release, platform, &platform.nightly_asset_name());
    Ok(Some(Available {
        version,
        package,
        installable: std::env::current_exe().is_ok_and(|path| platform::installable(&path)),
    }))
}

pub async fn download(
    available: &Available,
    progress: &AtomicU64,
) -> Result<Downloaded, &'static str> {
    let package = available
        .package
        .as_ref()
        .ok_or("此版本没有适用于当前平台且可校验的附件")?;
    let target = std::env::current_exe().map_err(|_| "无法定位当前程序")?;
    if !platform::installable(&target) {
        return Err("当前程序路径不支持原位更新，请下载后手动替换");
    }
    download_to(
        &client(Duration::from_secs(300))?,
        available.version.clone(),
        package,
        target,
        progress,
    )
    .await
}

async fn download_to(
    client: &Client,
    version: Version,
    package: &Package,
    target: PathBuf,
    progress: &AtomicU64,
) -> Result<Downloaded, &'static str> {
    let dir = target.parent().ok_or("无法定位程序目录")?;
    let name = target.file_name().ok_or("程序文件名无效")?;
    let mut partial_name = name.to_os_string();
    partial_name.push(".ica-update.part");
    let partial = dir.join(partial_name);
    let identity = partial_identity(package);
    let mut staged = new_update_temp(dir)?;
    let mut offset = restore_partial(&partial, &identity, package.size, staged.as_file_mut())
        .map_err(|_| "无法恢复临时更新")?;
    progress.store(offset, Ordering::Relaxed);

    loop {
        let mut request = client
            .get(package.url.clone())
            .header(ACCEPT_ENCODING, "identity");
        if offset > 0 {
            request = request.header(RANGE, format!("bytes={offset}-"));
        }
        let mut response = request.send().await.map_err(|_| "GitHub 更新下载失败")?;
        match response.status() {
            StatusCode::OK if offset > 0 => {
                // 服务端忽略 Range 时，直接将此次完整响应写到空文件。
                reset_partial(&partial, &mut staged, &mut offset, progress)?;
            }
            StatusCode::OK => {}
            StatusCode::PARTIAL_CONTENT
                if offset > 0 && valid_range(&response, offset, package.size) => {}
            StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE if offset > 0 => {
                reset_partial(&partial, &mut staged, &mut offset, progress)?;
                continue;
            }
            _ => return Err("GitHub 更新下载失败"),
        }
        if !is_identity_encoded(&response) {
            return Err("GitHub 更新使用了不支持的传输编码");
        }
        if response
            .content_length()
            .is_some_and(|len| len != package.size - offset)
        {
            return Err("下载长度与 GitHub 发布记录不符");
        }

        let mut length = offset;
        let mut oversized = false;
        loop {
            let block = match chunk(&mut response).await {
                Ok(Some(block)) => block,
                Ok(None) => break,
                Err(error) => {
                    if (offset + 1..package.size).contains(&length) {
                        save_partial(&partial, &identity, staged);
                    }
                    return Err(error);
                }
            };
            let block = block.as_ref();
            let end = length + block.len() as u64;
            if end > package.size {
                oversized = true;
                break;
            }
            staged.write_all(block).map_err(|_| "写入临时更新失败")?;
            length = end;
            progress.store(length, Ordering::Relaxed);
        }
        if !oversized && length < package.size {
            if length > offset {
                save_partial(&partial, &identity, staged);
            }
            return Err("更新校验失败：长度或 SHA-256 不符");
        }
        let file = staged.as_file_mut();
        if !oversized
            && file
                .rewind()
                .and_then(|()| matches_digest(file, package))
                .map_err(|_| "无法校验临时更新")?
        {
            discard_partial(&partial);
            break;
        }
        if offset == 0 {
            discard_partial(&partial);
            return Err(if oversized {
                "下载长度超过 GitHub 发布记录"
            } else {
                "更新校验失败：长度或 SHA-256 不符"
            });
        }
        // 即使服务端在内容变化时仍返回 206，也不能使用混合后的文件。
        reset_partial(&partial, &mut staged, &mut offset, progress)?;
    }
    if !package
        .platform
        .matches_binary(staged.as_file_mut(), package.size)
    {
        return Err("更新附件的程序格式或架构不符");
    }
    staged
        .as_file()
        .sync_all()
        .map_err(|_| "无法同步临时更新")?;
    Ok(Downloaded {
        version,
        target,
        staged: staged.into_temp_path(),
        package: package.clone(),
    })
}

fn new_update_temp(dir: &Path) -> Result<NamedTempFile, &'static str> {
    tempfile::Builder::new()
        .prefix(".ica-update-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|_| "程序目录不可写，请下载后手动替换")
}

fn partial_identity(package: &Package) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"ica-update-partial-v1");
    hash.update(package.digest);
    hash.update(package.size.to_le_bytes());
    hash.update(package.url.as_str());
    hash.finalize().into()
}

fn restore_partial(
    path: &Path,
    identity: &[u8; 32],
    size: u64,
    staged: &mut File,
) -> io::Result<u64> {
    // 固定路径只读；始终将数据复制到随机文件，避免改写旧缓存或其指向的其他文件。
    let Some(mut cached) = fs::symlink_metadata(path)
        .ok()
        .filter(fs::Metadata::is_file)
        .and_then(|_| File::open(path).ok())
    else {
        return Ok(0);
    };
    let mut trailer = [0; 32];
    let offset = cached
        .metadata()
        .map_or(0, |meta| meta.len().saturating_sub(trailer.len() as u64));
    if !(1..size).contains(&offset)
        || cached.seek(SeekFrom::Start(offset)).is_err()
        || cached.read_exact(&mut trailer).is_err()
        || trailer != *identity
        || cached.rewind().is_err()
    {
        return Ok(0);
    }
    if io::copy(&mut cached.take(offset), staged).ok() == Some(offset) {
        return Ok(offset);
    }
    staged.set_len(0)?;
    staged.rewind()?;
    Ok(0)
}

fn save_partial(path: &Path, identity: &[u8; 32], mut staged: NamedTempFile) {
    // 身份尾标与部分内容同时落盘，再替换缓存目录项，不原位写固定路径。
    let saved = staged
        .write_all(identity)
        .and_then(|()| staged.as_file().sync_all())
        .and_then(|()| staged.persist(path).map_err(|error| error.error));
    if let Err(error) = saved {
        tracing::warn!(%error, "未能保留更新下载进度");
    }
}

fn discard_partial(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "未能清理更新续传缓存");
    }
}

fn reset_partial(
    path: &Path,
    staged: &mut NamedTempFile,
    offset: &mut u64,
    progress: &AtomicU64,
) -> Result<(), &'static str> {
    discard_partial(path);
    staged
        .as_file()
        .set_len(0)
        .and_then(|()| staged.rewind())
        .map_err(|_| "无法重新开始下载更新")?;
    *offset = 0;
    progress.store(0, Ordering::Relaxed);
    Ok(())
}

fn valid_range(response: &Response, offset: u64, size: u64) -> bool {
    let headers = response.headers().get_all(CONTENT_RANGE);
    let mut values = headers.iter();
    values.next().is_some_and(|value| {
        value.as_bytes() == format!("bytes {offset}-{}/{size}", size - 1).as_bytes()
    }) && values.next().is_none()
        && is_identity_encoded(response)
        && response
            .content_length()
            .is_none_or(|len| len == size - offset)
}

fn is_identity_encoded(response: &Response) -> bool {
    response
        .headers()
        .get_all(CONTENT_ENCODING)
        .iter()
        .all(|value| value.as_bytes().eq_ignore_ascii_case(b"identity"))
}
