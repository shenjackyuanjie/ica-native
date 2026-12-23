//! Bridge HTTP 文件传输：只访问从同一连接取得的固定同步路由，不跟随重定向。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use reqwest::{Client, Url, redirect};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::model::MAX_IMAGE_BYTES;

use super::super::{StickerHub, is_supported_image, market::bounded, valid_segment};

const BRIDGE_LIMIT: usize = 15 * 1024 * 1024;
const MAX_SYNC_BYTES: usize = if MAX_IMAGE_BYTES < BRIDGE_LIMIT {
    MAX_IMAGE_BYTES
} else {
    BRIDGE_LIMIT
};
const MAX_STAGING_BYTES: usize = 256 * 1024 * 1024;

pub struct Plan {
    root: PathBuf,
    download: Vec<(String, String, Option<String>)>,
    pub upload: Vec<(String, String)>,
    local_dirs: Vec<String>,
    remote_dirs: Vec<String>,
}

impl Plan {
    pub fn new(hub: &StickerHub, manifest: &Value) -> Result<Self, &'static str> {
        let root = hub.library_root().ok_or("找不到账号贴图库")?;
        let mut remote = BTreeMap::new();
        let files = manifest["files"].as_array().ok_or("同步清单缺少文件列表")?;
        for file in files {
            let path = file["path"]
                .as_str()
                .filter(|p| valid_image_path(p))
                .ok_or("同步清单包含无效贴图路径")?;
            let sha = file["sha256"]
                .as_str()
                .filter(|sha| sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or("同步清单包含无效图片摘要")?;
            if remote.insert(path, sha.to_ascii_lowercase()).is_some() {
                return Err("同步清单包含重复路径");
            }
        }
        let mut dirs = BTreeSet::new();
        for dir in manifest["dirs"].as_array().ok_or("同步清单缺少分类列表")? {
            dirs.insert(
                dir.as_str()
                    .filter(|dir| valid_segment(dir))
                    .ok_or("同步清单包含无效分类")?,
            );
        }
        let local: BTreeMap<_, _> = hub
            .locals
            .iter()
            .map(|l| (l.rel_path.as_str(), l.sha256.as_str()))
            .collect();
        // 保留既有非破坏式合并语义：同路径冲突采用 Bridge 内容，单边缺失补齐，不推送删除。
        let download = remote
            .iter()
            .filter(|(p, sha)| local.get(**p).is_none_or(|s| s != sha))
            .map(|(&p, sha)| {
                (
                    p.to_owned(),
                    sha.clone(),
                    local.get(p).map(|s| (*s).to_owned()),
                )
            })
            .collect();
        let upload = local
            .iter()
            .filter(|(p, _)| !remote.contains_key(**p))
            .map(|(&p, &sha)| (p.to_owned(), sha.to_owned()))
            .collect();
        let local_dirs = dirs
            .iter()
            .filter(|dir| !hub.categories.iter().any(|local| local == **dir))
            .map(|dir| (**dir).to_owned())
            .collect();
        let remote_dirs = hub
            .categories
            .iter()
            .filter(|dir| !dirs.contains(dir.as_str()))
            .cloned()
            .collect();
        Ok(Self {
            root,
            download,
            upload,
            local_dirs,
            remote_dirs,
        })
    }

    pub fn has_remote_dirs(&self) -> bool {
        !self.remote_dirs.is_empty()
    }
    pub fn remote_dirs(&self) -> &[String] {
        &self.remote_dirs
    }
}

fn valid_image_path(path: &str) -> bool {
    path.matches('/').count() <= 1
        && path.split('/').all(valid_segment)
        && is_supported_image(Path::new(path))
}

/// 不跟随图库中的符号链接/Windows 重解析路径；未创建的末端成分允许随后原子落盘。
fn safe_path(root: &Path, rel: &str) -> Result<PathBuf, &'static str> {
    let mut dest = root.to_path_buf();
    if !rel.split('/').all(valid_segment) {
        return Err("贴图路径无效");
    }
    for part in rel.split('/') {
        dest.push(part);
        match fs::symlink_metadata(&dest) {
            Ok(meta) if meta.is_symlink() => return Err("贴图路径包含符号链接"),
            #[cfg(windows)]
            Ok(meta) if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 => {
                return Err("贴图路径包含重解析点");
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("无法检查贴图路径"),
        }
    }
    Ok(dest)
}

pub struct Completed {
    root: PathBuf,
    files: Vec<(tempfile::NamedTempFile, String, Option<String>)>,
    dirs: Vec<String>,
    uploaded: usize,
}

impl Completed {
    pub fn apply(self) -> Result<(usize, usize), &'static str> {
        for name in self.dirs {
            fs::create_dir(safe_path(&self.root, &name)?)
                .or_else(|e| {
                    if e.kind() == std::io::ErrorKind::AlreadyExists {
                        Ok(())
                    } else {
                        Err(e)
                    }
                })
                .map_err(|_| "创建同步分类失败")?;
        }
        let mut downloaded = 0;
        for (temp, rel, before) in self.files {
            let dest = safe_path(&self.root, &rel)?;
            let matches = match before {
                Some(sha) => local_image(&dest).is_ok_and(|bytes| digest(&bytes) == sha),
                None => !dest.exists(),
            };
            if !matches {
                return Err("本地贴图在同步期间已更新，请重新同步");
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|_| "创建同步分类失败")?;
            }
            temp.persist(dest).map_err(|_| "保存同步贴图失败")?;
            downloaded += 1;
        }
        Ok((downloaded, self.uploaded))
    }
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn local_image(path: &Path) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| "读取本地贴图失败")?
        .take((MAX_SYNC_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取本地贴图失败")?;
    if bytes.is_empty() || bytes.len() > MAX_SYNC_BYTES {
        return Err("本地贴图体积超限");
    }
    Ok(bytes)
}

pub fn start(
    base: &str,
    token: String,
    plan: Plan,
    alive: Arc<AtomicBool>,
    waker: Option<cpui::Waker>,
) -> Result<mpsc::Receiver<Result<Completed, &'static str>>, &'static str> {
    let url = Url::parse(&format!(
        "{}/api/sticker-sync/file",
        base.trim_end_matches('/')
    ))
    .map_err(|_| "Bridge 同步地址无效")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Bridge 同步地址无效");
    }
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("ica-sticker-sync".into())
        .spawn(move || {
            let res = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| "启动贴图同步失败")
                .and_then(|runtime| runtime.block_on(transfer(url, &token, plan, &alive)));
            let _ = tx.send(res);
            if let Some(waker) = waker {
                waker.wake();
            }
        })
        .map_err(|_| "启动贴图同步失败")?;
    Ok(rx)
}

async fn transfer(
    url: Url,
    token: &str,
    plan: Plan,
    alive: &AtomicBool,
) -> Result<Completed, &'static str> {
    let check = || {
        alive
            .load(Ordering::Acquire)
            .then_some(())
            .ok_or("贴图同步已取消")
    };
    let client = Client::builder()
        .redirect(redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "初始化同步客户端失败")?;
    let mut result = Completed {
        root: plan.root,
        dirs: plan.local_dirs,
        files: Vec::new(),
        uploaded: 0,
    };
    let mut remaining = MAX_STAGING_BYTES;
    for (rel, sha, previous) in plan.download {
        check()?;
        let response = client
            .get(file_url(&url, &rel))
            .header("X-Sticker-Token", token)
            .send()
            .await
            .map_err(|_| "下载同步贴图失败")?;
        let bytes = bounded(response, MAX_SYNC_BYTES.min(remaining)).await?;
        check()?;
        if digest(&bytes) != sha || crate::media::viewer::decode(&bytes).is_none() {
            return Err("下载贴图未通过完整性验证");
        }
        remaining -= bytes.len();
        let mut dest = tempfile::Builder::new()
            .prefix(".sync-")
            .tempfile_in(&result.root)
            .map_err(|_| "无法暂存同步贴图")?;
        dest.write_all(&bytes).map_err(|_| "无法暂存同步贴图")?;
        result.files.push((dest, rel, previous));
    }
    for (rel, sha) in plan.upload {
        check()?;
        let bytes = local_image(&safe_path(&result.root, &rel)?)?;
        if digest(&bytes) != sha {
            return Err("本地贴图在同步期间已更新，请重新同步");
        }
        check()?;
        let response = client
            .put(file_url(&url, &rel))
            .header("X-Sticker-Token", token)
            .header("Content-Type", "application/octet-stream")
            .body(bytes)
            .send()
            .await
            .map_err(|_| "上传同步贴图失败")?;
        if !response.status().is_success() {
            return Err("Bridge 拒绝同步贴图");
        }
        result.uploaded += 1;
    }
    check()?;
    Ok(result)
}

fn file_url(endpoint: &Url, rel: &str) -> Url {
    let mut url = endpoint.clone();
    url.query_pairs_mut().append_pair("path", rel);
    url
}
