//! 固定官方 GitHub 发布源；网络数据只负责选版本与核对附件。

#[cfg(test)]
mod tests;

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use reqwest::{Client, Response, Url, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::TempPath;

const API: &str = "https://api.github.com/repos/shenjackyuanjie/ica-native/releases?per_page=50";
pub const RELEASES: &str = "https://github.com/shenjackyuanjie/ica-native/releases";
const MAX_FEED: usize = 8 * 1024 * 1024;
const MAX_BINARY: u64 = 128 * 1024 * 1024;

#[derive(Clone)]
pub struct Available {
    pub version: Version,
    pub package: Option<Package>,
}

#[derive(Clone)]
pub struct Package {
    url: Url,
    pub size: u64,
    digest: [u8; 32],
}

pub struct Downloaded {
    pub version: Version,
    pub target: PathBuf,
    pub staged: TempPath,
    package: Package,
}

impl Downloaded {
    pub fn recheck(&self) -> Result<(), &'static str> {
        let file = std::fs::File::open(&self.staged).map_err(|_| "无法读取已下载的更新")?;
        let mut hash = Sha256::new();
        let mut file = file.take(self.package.size + 1);
        let mut n = 0;
        let mut buffer = [0; 8192];
        loop {
            let read = file.read(&mut buffer).map_err(|_| "重新校验下载失败")?;
            if read == 0 {
                break;
            }
            n += read as u64;
            hash.update(&buffer[..read]);
        }
        if n != self.package.size || hash.finalize()[..] != self.package.digest {
            return Err("已下载文件发生变化，请重新下载");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    state: String,
}

fn pick(releases: Vec<Release>, current: &Version) -> Option<Available> {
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
    let package = package(&version, &release);
    Some(Available { version, package })
}

fn package(version: &Version, release: &Release) -> Option<Package> {
    let name = format!("ica-native-windows-amd64-{version}.exe");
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
    })
}

fn client(timeout: Duration) -> Result<Client, &'static str> {
    Client::builder()
        .https_only(true)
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
    let current = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| "当前版本号无效")?;
    let mut response = client(Duration::from_secs(20))?
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| "无法连接 GitHub")?;
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            403 | 429 => "GitHub 请求受限，请稍后再试",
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
    let releases = serde_json::from_slice(&bytes).map_err(|_| "GitHub 发布列表格式不受支持")?;
    Ok(pick(releases, &current))
}

pub async fn download(
    available: &Available,
    progress: &AtomicU64,
) -> Result<Downloaded, &'static str> {
    let package = available
        .package
        .as_ref()
        .ok_or("此版本没有可校验的 Windows x64 附件")?;
    let target = std::env::current_exe().map_err(|_| "无法定位当前程序")?;
    if !std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_file()) {
        return Err("当前程序路径不支持原位更新，请下载后手动替换");
    }
    let dir = target.parent().ok_or("无法定位程序目录")?;
    let mut staged = tempfile::Builder::new()
        .prefix(".ica-update-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|_| "程序目录不可写，请下载后手动替换")?;
    let mut response = client(Duration::from_secs(300))?
        .get(package.url.clone())
        .send()
        .await
        .and_then(Response::error_for_status)
        .map_err(|_| "GitHub 更新下载失败")?;
    if response
        .content_length()
        .is_some_and(|len| len != package.size)
    {
        return Err("下载长度与 GitHub 发布记录不符");
    }
    let mut hash = Sha256::new();
    let mut length = 0;
    while let Some(block) = chunk(&mut response).await? {
        let block = block.as_ref();
        length += block.len() as u64;
        if length > package.size {
            return Err("下载长度超过 GitHub 发布记录");
        }
        staged.write_all(block).map_err(|_| "写入临时更新失败")?;
        hash.update(block);
        progress.store(length, Ordering::Relaxed);
    }
    if length != package.size || hash.finalize()[..] != package.digest {
        return Err("更新校验失败：长度或 SHA-256 不符");
    }
    if !windows_x64(staged.as_file_mut(), length) {
        return Err("更新附件不是 Windows x64 可执行程序");
    }
    staged
        .as_file()
        .sync_all()
        .map_err(|_| "无法同步临时更新")?;
    Ok(Downloaded {
        version: available.version.clone(),
        target,
        staged: staged.into_temp_path(),
        package: package.clone(),
    })
}

fn windows_x64(mut file: impl Read + Seek, length: u64) -> bool {
    let mut dos = [0; 64];
    if file.seek(SeekFrom::Start(0)).is_err()
        || file.read_exact(&mut dos).is_err()
        || &dos[..2] != b"MZ"
    {
        return false;
    }
    let offset = u64::from(u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]));
    let mut pe = [0; 26];
    offset >= 64
        && offset + 26 <= length
        && file.seek(SeekFrom::Start(offset)).is_ok()
        && file.read_exact(&mut pe).is_ok()
        && &pe[..6] == b"PE\0\0\x64\x86"
        && pe[24..26] == [0x0b, 0x02]
        && pe[23] & 0x20 == 0
}
