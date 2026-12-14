//! 本地贴图库、分类目录、在线表情搜索、漫游表情与 Bridge 双向同步（C17, C18, C19, G15）。

use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use cpui::{Bitmap, FileDialog, FileDialogOutcome, IconName, Ui};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Draft;
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, MAX_IMAGE_BYTES};

const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

#[derive(Clone)]
pub struct LocalSticker {
    pub rel_path: String,
    pub category: String,
    pub name: String,
    pub full_path: PathBuf,
    pub sha256: String,
    /// 导入或替换该文件的修改时间；加载时读一次，仅供倒序显示。
    pub modified: Option<std::time::SystemTime>,
    pub thumb: Option<Bitmap>,
}

#[derive(Clone)]
pub struct RemoteSticker {
    pub url: String,
    pub thumb_url: String,
    pub bytes: Option<Arc<[u8]>>,
    pub thumb: Option<Bitmap>,
    pub loading: bool,
}

type StickerDownloadResult = (String, Result<Arc<[u8]>, String>);

#[derive(Default)]
pub struct StickerHub {
    pub loaded: bool,
    pub dir: Option<PathBuf>,
    pub categories: Vec<String>,
    pub selected_category: String,
    /// 本地贴图按修改时间倒序显示；由偏好每帧写入，选择器只读。
    pub newest_stickers: bool,
    pub new_category: String,
    pub locals: Vec<LocalSticker>,
    pub importing: bool,
    pub notice: Option<String>,

    // C18: 漫游表情
    pub roaming_loading: bool,
    pub roaming: Vec<RemoteSticker>,

    // C19: 在线搜索
    pub online_query: String,
    pub online_cursor: String,
    pub online_next_cursor: String,
    pub online_loading: bool,
    pub online_results: Vec<RemoteSticker>,

    // 下载远程贴图结果通道
    dl_tx: Option<mpsc::Sender<StickerDownloadResult>>,
    dl_rx: Option<mpsc::Receiver<StickerDownloadResult>>,

    // G15: Bridge 同步状态
    pub sync_busy: bool,
    pub sync_token: Option<String>,
    pub sync_account: Option<usize>,
    sync_rx: Option<mpsc::Receiver<Result<String, String>>>,
}

pub fn stickers_dir() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("ICA_CPUI_STICKERS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return Some(dir);
    }
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    #[cfg(not(windows))]
    let base = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))?;
    Some(base.join("ica-cpui").join("stickers"))
}

pub fn valid_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg.starts_with('.')
        && !seg.contains('/')
        && !seg.contains('\\')
        && !seg
            .chars()
            .any(|c| c.is_control() || "<>:\"|?*".contains(c))
}

fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|ext| ext.eq_ignore_ascii_case(e)))
}

/// 修改时间只反映文件本身；读不到就用 None，排序时自然落到末尾。
fn modified_at(entry: &fs::DirEntry) -> Option<std::time::SystemTime> {
    entry.metadata().ok().and_then(|meta| meta.modified().ok())
}

fn make_thumb(bytes: &[u8]) -> Option<Bitmap> {
    let img = crate::viewer::decode(bytes)?;
    let thumb = img.thumbnail(48, 48).into_rgba8();
    Bitmap::from_rgba(thumb.width(), thumb.height(), thumb.into_raw())
}

impl StickerHub {
    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.reload();
    }

    pub fn reload(&mut self) {
        self.loaded = true;
        self.locals.clear();
        self.categories.clear();
        let Some(root) = stickers_dir() else {
            return;
        };
        self.dir = Some(root.clone());
        let _ = fs::create_dir_all(&root);
        let Ok(entries) = fs::read_dir(&root) else {
            return;
        };
        let mut cats = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !valid_segment(&name) {
                continue;
            }
            if path.is_dir() {
                cats.push(name.clone());
                if let Ok(sub) = fs::read_dir(&path) {
                    for item in sub.flatten() {
                        let sp = item.path();
                        let sname = item.file_name().to_string_lossy().into_owned();
                        if sp.is_file()
                            && valid_segment(&sname)
                            && is_supported_image(&sp)
                            && let Ok(bytes) = fs::read(&sp)
                            && bytes.len() <= MAX_IMAGE_BYTES
                        {
                            let sha256 = hex::encode(Sha256::digest(&bytes));
                            self.locals.push(LocalSticker {
                                rel_path: format!("{name}/{sname}"),
                                category: name.clone(),
                                name: sname,
                                modified: modified_at(&item),
                                full_path: sp,
                                sha256,
                                thumb: make_thumb(&bytes),
                            });
                        }
                    }
                }
            } else if path.is_file()
                && is_supported_image(&path)
                && let Ok(bytes) = fs::read(&path)
                && bytes.len() <= MAX_IMAGE_BYTES
            {
                let sha256 = hex::encode(Sha256::digest(&bytes));
                self.locals.push(LocalSticker {
                    rel_path: name.clone(),
                    category: String::new(),
                    name,
                    modified: modified_at(&entry),
                    full_path: path,
                    sha256,
                    thumb: make_thumb(&bytes),
                });
            }
        }
        cats.sort();
        self.categories = cats;
        self.locals.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    }

    /// 选择器的可见列表：默认沿用按路径排好的旧顺序。
    ///
    /// 开启后按文件修改时间倒序，同一时间保持路径顺序（稳定排序），
    /// 且只影响显示层，不改动 locals 本身与同步、移动所用的顺序。
    pub fn picker_items(&self, newest_first: bool) -> Vec<LocalSticker> {
        let mut items: Vec<LocalSticker> = self
            .locals
            .iter()
            .filter(|sticker| sticker.category == self.selected_category)
            .cloned()
            .collect();
        if newest_first {
            items.sort_by(|a, b| {
                b.modified
                    .cmp(&a.modified)
                    .then_with(|| a.rel_path.cmp(&b.rel_path))
            });
        }
        items
    }

    pub fn create_category(&mut self, name: &str) -> Result<(), &'static str> {
        let trimmed = name.trim();
        if !valid_segment(trimmed) {
            return Err("分类名不能包含路径分隔符或特殊字符");
        }
        let Some(root) = self.dir.clone().or_else(stickers_dir) else {
            return Err("无法定位贴图目录");
        };
        fs::create_dir_all(root.join(trimmed)).map_err(|_| "创建贴图分类失败")?;
        self.selected_category = trimmed.to_owned();
        self.reload();
        Ok(())
    }

    pub fn import_files(&mut self, paths: &[PathBuf]) -> Result<usize, &'static str> {
        self.ensure_loaded();
        let Some(root) = self.dir.clone().or_else(stickers_dir) else {
            return Err("无法定位贴图目录");
        };
        let target_dir = if self.selected_category.is_empty() {
            root
        } else {
            root.join(&self.selected_category)
        };
        fs::create_dir_all(&target_dir).map_err(|_| "无法创建贴图目录")?;
        let mut count = 0usize;
        for src in paths {
            if !src.is_file() || !is_supported_image(src) {
                continue;
            }
            let Some(name) = src.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !valid_segment(name) {
                continue;
            }
            let Ok(bytes) = fs::read(src) else {
                continue;
            };
            if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
                continue;
            }
            if crate::viewer::decode(&bytes).is_none() {
                continue;
            }
            let dest = target_dir.join(name);
            if fs::write(&dest, bytes).is_ok() {
                count += 1;
            }
        }
        self.reload();
        Ok(count)
    }

    pub fn delete_local(&mut self, rel_path: &str) -> Result<(), &'static str> {
        if let Some(pos) = self.locals.iter().position(|s| s.rel_path == rel_path) {
            let full = self.locals[pos].full_path.clone();
            fs::remove_file(full).map_err(|_| "删除贴图失败")?;
            self.reload();
        }
        Ok(())
    }

    pub fn move_local(&mut self, rel_path: &str, category: &str) -> Result<(), &'static str> {
        let Some(root) = self.dir.clone().or_else(stickers_dir) else {
            return Err("无法定位贴图目录");
        };
        if !category.is_empty() && !valid_segment(category) {
            return Err("目标分类无效");
        }
        let Some(item) = self.locals.iter().find(|s| s.rel_path == rel_path).cloned() else {
            return Err("找不到贴图");
        };
        let dest_dir = if category.is_empty() {
            root
        } else {
            root.join(category)
        };
        fs::create_dir_all(&dest_dir).map_err(|_| "创建目标目录失败")?;
        fs::rename(&item.full_path, dest_dir.join(&item.name)).map_err(|_| "移动贴图失败")?;
        self.reload();
        Ok(())
    }

    pub fn poll(&mut self) {
        if let Some(rx) = &self.dl_rx {
            let mut updates = Vec::new();
            while let Ok(item) = rx.try_recv() {
                updates.push(item);
            }
            for (url, res) in updates {
                for list in [&mut self.roaming, &mut self.online_results] {
                    for entry in list.iter_mut() {
                        if entry.url == url || entry.thumb_url == url {
                            entry.loading = false;
                            if let Ok(bytes) = &res {
                                entry.thumb = make_thumb(bytes);
                                entry.bytes = Some(bytes.clone());
                            }
                        }
                    }
                }
            }
        }
        if let Some(rx) = &self.sync_rx
            && let Ok(res) = rx.try_recv()
        {
            self.sync_busy = false;
            self.sync_rx = None;
            match res {
                Ok(msg) => self.notice = Some(msg),
                Err(err) => self.notice = Some(format!("同步失败：{err}")),
            }
            self.reload();
        }
    }

    fn fetch_remote(&mut self, ui: &Ui<'_>, url: &str) {
        if self.dl_tx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.dl_tx = Some(tx);
            self.dl_rx = Some(rx);
        }
        let Some(tx) = self.dl_tx.clone() else {
            return;
        };
        let url_owned = url.to_owned();
        let waker = ui.waker();
        for list in [&mut self.roaming, &mut self.online_results] {
            for entry in list.iter_mut() {
                if entry.url == url_owned || entry.thumb_url == url_owned {
                    entry.loading = true;
                }
            }
        }
        std::thread::Builder::new()
            .name("ica-cpui-sticker-dl".into())
            .spawn(move || {
                let res = (|| -> Result<Arc<[u8]>, String> {
                    let parsed =
                        reqwest::Url::parse(&url_owned).map_err(|_| "地址无效".to_owned())?;
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|_| "运行时创建失败".to_owned())?;
                    let bytes = rt.block_on(async {
                        let resp = reqwest::Client::builder()
                            .timeout(std::time::Duration::from_secs(15))
                            .build()
                            .map_err(|_| "请求初始化失败".to_owned())?
                            .get(parsed)
                            .send()
                            .await
                            .map_err(|_| "下载失败".to_owned())?;
                        let data = resp.bytes().await.map_err(|_| "读取失败".to_owned())?;
                        if data.is_empty() || data.len() > MAX_IMAGE_BYTES {
                            return Err("图片大小超出限制".to_owned());
                        }
                        Ok::<_, String>(Arc::from(data.to_vec()))
                    })?;
                    Ok(bytes)
                })();
                let _ = tx.send((url_owned, res));
                waker.wake();
            })
            .ok();
    }
}

pub fn on_event(chat: &mut Chat, _uin: i64, event: &BridgeEvent) {
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    if event.name() == "commandFailed" && data["kind"].as_str() == Some("socketApiCall") {
        match data["event"].as_str() {
            Some("getRoamingStamp") => {
                chat.favorites.stickers.roaming_loading = false;
                chat.favorites.stickers.notice = Some("获取漫游表情失败".into());
            }
            Some("searchEmoticons") => {
                chat.favorites.stickers.online_loading = false;
                chat.favorites.stickers.notice = Some("搜索在线表情失败".into());
            }
            Some(s) if s.starts_with("stickerSync:") => {
                chat.favorites.stickers.sync_busy = false;
                chat.favorites.stickers.notice = Some("Bridge 表情同步失败".into());
            }
            _ => {}
        }
        return;
    }
    if event.name() != "socketApiResponse" {
        return;
    }
    let api = data["event"].as_str().unwrap_or_default();
    let ack = &data["ack"];
    match api {
        "getRoamingStamp" => {
            chat.favorites.stickers.roaming_loading = false;
            let mut list = Vec::new();
            collect_urls(ack, &mut list);
            chat.favorites.stickers.roaming = list
                .into_iter()
                .map(|url| RemoteSticker {
                    thumb_url: url.clone(),
                    url,
                    bytes: None,
                    thumb: None,
                    loading: false,
                })
                .collect();
            if chat.favorites.stickers.roaming.is_empty() {
                chat.favorites.stickers.notice = Some("暂无漫游表情".into());
            }
        }
        "searchEmoticons" => {
            chat.favorites.stickers.online_loading = false;
            let page = ack.as_array().and_then(|a| a.first()).unwrap_or(ack);
            if let Some(err) = page.get("error").and_then(Value::as_str) {
                chat.favorites.stickers.notice = Some(format!("搜索失败：{err}"));
                return;
            }
            if let Some(items) = page.get("items").and_then(Value::as_array) {
                let mut rows = Vec::new();
                for item in items {
                    let Some(url) = item.get("url").and_then(Value::as_str) else {
                        continue;
                    };
                    let thumb_url = item
                        .get("thumbnail")
                        .and_then(Value::as_str)
                        .unwrap_or(url)
                        .to_owned();
                    rows.push(RemoteSticker {
                        url: url.to_owned(),
                        thumb_url,
                        bytes: None,
                        thumb: None,
                        loading: false,
                    });
                }
                if chat.favorites.stickers.online_cursor.is_empty() {
                    chat.favorites.stickers.online_results = rows;
                } else {
                    chat.favorites.stickers.online_results.extend(rows);
                }
                chat.favorites.stickers.online_next_cursor = page
                    .get("nextCursor")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
            }
        }
        "stickerSync:requestToken" => {
            let res = ack.as_array().and_then(|a| a.first()).unwrap_or(ack);
            if res.get("ok").and_then(Value::as_bool) == Some(true)
                && let Some(token) = res.get("token").and_then(Value::as_str)
            {
                chat.favorites.stickers.sync_token = Some(token.to_owned());
                if let Some(acc) = chat.favorites.stickers.sync_account {
                    let uid = chat.account_uid(acc);
                    let _ = chat.send_command(
                        uid,
                        IcaCommand::SocketApiCall {
                            event: "stickerSync:manifest".into(),
                            args: vec![],
                            expect_ack: true,
                        },
                    );
                }
            } else {
                chat.favorites.stickers.sync_busy = false;
                chat.favorites.stickers.notice = Some("获取同步令牌失败".into());
            }
        }
        "stickerSync:manifest" => {
            let res = ack.as_array().and_then(|a| a.first()).unwrap_or(ack);
            let Some(token) = chat.favorites.stickers.sync_token.clone() else {
                chat.favorites.stickers.sync_busy = false;
                return;
            };
            let Some(acc) = chat.favorites.stickers.sync_account else {
                chat.favorites.stickers.sync_busy = false;
                return;
            };
            let Some(base_url) = chat
                .bridge
                .as_ref()
                .and_then(|b| b.http_url(acc))
                .map(str::to_owned)
            else {
                chat.favorites.stickers.sync_busy = false;
                chat.favorites.stickers.notice = Some("无法确定 Bridge HTTP 地址".into());
                return;
            };
            start_bidirectional_sync(chat, acc, &base_url, &token, res);
        }
        _ => {}
    }
}

fn collect_urls(val: &Value, out: &mut Vec<String>) {
    if let Some(s) = val.as_str() {
        if s.starts_with("http://") || s.starts_with("https://") {
            out.push(s.to_owned());
        }
    } else if let Some(arr) = val.as_array() {
        for v in arr {
            collect_urls(v, out);
        }
    } else if let Some(obj) = val.as_object() {
        for v in obj.values() {
            collect_urls(v, out);
        }
    }
}

fn start_bidirectional_sync(
    chat: &mut Chat,
    account: usize,
    base_url: &str,
    token: &str,
    manifest: &Value,
) {
    let hub = &mut chat.favorites.stickers;
    hub.ensure_loaded();
    let Some(root) = hub.dir.clone().or_else(stickers_dir) else {
        hub.sync_busy = false;
        hub.notice = Some("无法定位本地贴图目录".into());
        return;
    };

    let remote_files: Vec<(String, String)> = manifest
        .get("files")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|f| {
                    let p = f.get("path").and_then(Value::as_str)?;
                    let sha = f.get("sha256").and_then(Value::as_str).unwrap_or_default();
                    Some((p.to_owned(), sha.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default();
    let remote_dirs: HashSet<String> = manifest
        .get("dirs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let missing_dirs: Vec<String> = hub
        .categories
        .iter()
        .filter(|c| !remote_dirs.contains(*c))
        .cloned()
        .collect();
    if !missing_dirs.is_empty() {
        let uid = chat.account_uid(account);
        let _ = chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "stickerSync:mkdir".into(),
                args: vec![json!({ "dirs": missing_dirs })],
                expect_ack: true,
            },
        );
    }

    let local_map: HashMap<String, (PathBuf, String)> = chat
        .favorites
        .stickers
        .locals
        .iter()
        .map(|l| (l.rel_path.clone(), (l.full_path.clone(), l.sha256.clone())))
        .collect();
    let remote_map: HashMap<String, String> = remote_files.into_iter().collect();

    let to_download: Vec<String> = remote_map
        .iter()
        .filter(|(p, sha)| local_map.get(*p).is_none_or(|(_, lsha)| lsha != *sha))
        .map(|(p, _)| p.clone())
        .collect();
    let to_upload: Vec<(String, PathBuf)> = local_map
        .iter()
        .filter(|(p, _)| !remote_map.contains_key(*p))
        .map(|(p, (fp, _))| (p.clone(), fp.clone()))
        .collect();

    let (tx, rx) = mpsc::channel();
    chat.favorites.stickers.sync_rx = Some(rx);
    let base = base_url.trim_end_matches('/').to_owned();
    let tok = token.to_owned();
    std::thread::Builder::new()
        .name("ica-cpui-sticker-sync".into())
        .spawn(move || {
            let res = (|| -> Result<String, String> {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "同步运行时创建失败".to_owned())?;
                rt.block_on(async {
                    let client = reqwest::Client::builder()
                        .timeout(std::time::Duration::from_secs(20))
                        .build()
                        .map_err(|_| "HTTP 客户端失败".to_owned())?;
                    let mut downloaded = 0usize;
                    let mut uploaded = 0usize;
                    for rel in to_download {
                        if rel.contains("..") || rel.contains('\\') {
                            continue;
                        }
                        let url = format!(
                            "{base}/api/sticker-sync/file?path={}",
                            urlencoding::encode(&rel)
                        );
                        if let Ok(resp) = client
                            .get(&url)
                            .header("X-Sticker-Token", &tok)
                            .send()
                            .await
                            && resp.status().is_success()
                            && let Ok(bytes) = resp.bytes().await
                        {
                            let dest = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                            if let Some(parent) = dest.parent() {
                                let _ = fs::create_dir_all(parent);
                            }
                            if fs::write(&dest, &bytes).is_ok() {
                                downloaded += 1;
                            }
                        }
                    }
                    for (rel, path) in to_upload {
                        if let Ok(bytes) = fs::read(&path) {
                            let url = format!(
                                "{base}/api/sticker-sync/file?path={}",
                                urlencoding::encode(&rel)
                            );
                            if let Ok(resp) = client
                                .put(&url)
                                .header("X-Sticker-Token", &tok)
                                .body(bytes)
                                .send()
                                .await
                                && resp.status().is_success()
                            {
                                uploaded += 1;
                            }
                        }
                    }
                    Ok(format!(
                        "双向同步完成：下载 {downloaded} 张，上传 {uploaded} 张"
                    ))
                })
            })();
            let _ = tx.send(res);
        })
        .ok();
}

pub fn show_local_stickers(
    ui: &mut Ui<'_>,
    hub: &mut StickerHub,
    draft: &mut Draft,
    online_uid: Option<i64>,
    account: usize,
    pending_cmd: &mut Option<(Option<i64>, IcaCommand)>,
) -> bool {
    hub.ensure_loaded();
    hub.poll();

    if hub.importing {
        match ui.file_dialog_outcome("sticker-import-files") {
            Some(FileDialogOutcome::Chosen(paths)) => {
                hub.importing = false;
                match hub.import_files(paths) {
                    Ok(n) => hub.notice = Some(format!("已导入 {n} 张本地贴图")),
                    Err(e) => hub.notice = Some(e.to_owned()),
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                hub.importing = false;
            }
            Some(_) | None => {}
        }
    }

    let mut attached = false;
    let mut delete_rel: Option<String> = None;
    let mut create_cat = false;

    ui.row().w_fill().gap(4).items_center().children(|ui| {
        if ui.button("导入贴图").outline().small().clicked() {
            hub.importing = true;
            ui.show_file_dialog(
                "sticker-import-files",
                FileDialog::open_files()
                    .title("选择贴图图片")
                    .filter("图片", EXTENSIONS),
            );
        }
        if online_uid.is_some()
            && ui
                .button(if hub.sync_busy {
                    "同步中…"
                } else {
                    "同步 Bridge"
                })
                .outline()
                .small()
                .disabled(hub.sync_busy)
                .clicked()
        {
            hub.sync_busy = true;
            hub.sync_account = Some(account);
            *pending_cmd = Some((
                online_uid,
                IcaCommand::SocketApiCall {
                    event: "stickerSync:requestToken".into(),
                    args: vec![],
                    expect_ack: true,
                },
            ));
        }
        if ui.button("刷新").ghost().small().clicked() {
            hub.reload();
        }
    });

    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let inp = ui
            .text_input(&mut hub.new_category)
            .placeholder("新建分类名称")
            .aria_label("新建贴图分类")
            .w_fill()
            .response();
        if (inp.submitted() || ui.button("新建分类").ghost().small().clicked())
            && !hub.new_category.trim().is_empty()
        {
            create_cat = true;
        }
    });
    if create_cat {
        let name = hub.new_category.clone();
        match hub.create_category(&name) {
            Ok(()) => {
                hub.new_category.clear();
                hub.notice = Some(format!("已创建分类：{name}"));
            }
            Err(e) => hub.notice = Some(e.to_owned()),
        }
    }

    ui.flow().w_fill().gap(4).children(|ui| {
        if ui
            .button("默认")
            .small()
            .when(hub.selected_category.is_empty(), |b| b.primary())
            .clicked()
        {
            hub.selected_category.clear();
        }
        for cat in &hub.categories {
            let active = hub.selected_category == *cat;
            if ui
                .button(cat)
                .small()
                .when(active, |b| b.primary())
                .clicked()
            {
                hub.selected_category = cat.clone();
            }
        }
    });

    if let Some(notice) = &hub.notice {
        ui.text(notice).text_sm().muted();
    }

    let sel_cat = hub.selected_category.clone();
    let newest_first = hub.newest_stickers;
    let visible = hub.picker_items(newest_first);

    if visible.is_empty() {
        ui.text("当前分类暂无本地贴图，可点击「导入贴图」。")
            .text_sm()
            .muted();
        return false;
    }

    let mut picked: Option<PathBuf> = None;
    let mut move_target: Option<(String, String)> = None;
    let cats = hub.categories.clone();
    ui.scroll().w_fill().h(170).children(|ui| {
        ui.flow().gap(6).children(|ui| {
            for (idx, item) in visible.iter().enumerate() {
                ui.key(("local-sticker", idx, &item.rel_path), |ui| {
                    ui.row()
                        .bg_muted()
                        .rounded_md()
                        .items_center()
                        .gap(2)
                        .children(|ui| {
                            let clicked = if let Some(bitmap) = &item.thumb {
                                let (w, h) = bitmap.size();
                                let scale = 32.0 / w.max(h).max(1) as f32;
                                ui.stack().size(38, 38).center().children(|ui| {
                                    ui.image(bitmap).size(w as f32 * scale, h as f32 * scale);
                                    ui.button("")
                                        .w(38)
                                        .large()
                                        .link()
                                        .aria_label(&item.name)
                                        .tooltip(&item.name)
                                        .clicked()
                                })
                            } else {
                                ui.button(&item.name).small().ghost().clicked()
                            };
                            if clicked {
                                picked = Some(item.full_path.clone());
                            }
                            if !cats.is_empty()
                                && let Some(first_other) = cats.iter().find(|c| **c != sel_cat)
                                && ui
                                    .button("移")
                                    .ghost()
                                    .small()
                                    .tooltip(format!("移动到 {first_other}"))
                                    .clicked()
                            {
                                move_target = Some((item.rel_path.clone(), first_other.clone()));
                            }
                            if super::toolbar::icon(ui, IconName::Close, "删除贴图").clicked() {
                                delete_rel = Some(item.rel_path.clone());
                            }
                        });
                });
            }
        });
    });

    if let Some(path) = picked
        && let Ok(bytes) = fs::read(path)
    {
        let res = draft
            .attachments
            .append(std::iter::once(Ok(Arc::from(bytes))));
        attached = res.is_ok();
        draft.attached(ui, res);
    }
    if let Some((rel, target)) = move_target {
        let _ = hub.move_local(&rel, &target);
    }
    if let Some(rel) = delete_rel {
        let _ = hub.delete_local(&rel);
    }
    attached
}

pub fn show_roaming_or_online(
    ui: &mut Ui<'_>,
    hub: &mut StickerHub,
    draft: &mut Draft,
    online_uid: Option<i64>,
    is_online_search: bool,
    pending_cmd: &mut Option<(Option<i64>, IcaCommand)>,
) -> bool {
    hub.poll();
    let mut attached = false;
    let mut download_url: Option<String> = None;
    let mut attach_bytes: Option<Arc<[u8]>> = None;
    let mut save_bytes: Option<(String, Arc<[u8]>)> = None;

    if is_online_search {
        let mut search_now = false;
        let mut load_more = false;
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            let inp = ui
                .text_input(&mut hub.online_query)
                .placeholder("输入关键词搜索在线表情")
                .aria_label("搜索在线表情")
                .w_fill()
                .response();
            if (inp.submitted() || ui.button("搜索").primary().small().clicked())
                && !hub.online_query.trim().is_empty()
            {
                search_now = true;
            }
        });
        if search_now {
            if let Some(uid) = online_uid {
                hub.online_cursor.clear();
                hub.online_loading = true;
                *pending_cmd = Some((
                    Some(uid),
                    IcaCommand::SocketApiCall {
                        event: "searchEmoticons".into(),
                        args: vec![json!(hub.online_query.trim()), json!("")],
                        expect_ack: true,
                    },
                ));
            } else {
                hub.notice = Some("需要连接 Bridge 才能搜索在线表情".into());
            }
        }
        if !hub.online_next_cursor.is_empty()
            && !hub.online_loading
            && ui.button("加载更多结果").outline().small().clicked()
        {
            load_more = true;
        }
        if load_more && let Some(uid) = online_uid {
            let cursor = hub.online_next_cursor.clone();
            hub.online_cursor = cursor.clone();
            hub.online_loading = true;
            *pending_cmd = Some((
                Some(uid),
                IcaCommand::SocketApiCall {
                    event: "searchEmoticons".into(),
                    args: vec![json!(hub.online_query.trim()), json!(cursor)],
                    expect_ack: true,
                },
            ));
        }
    } else if ui
        .button(if hub.roaming_loading {
            "拉取中…"
        } else {
            "拉取漫游表情"
        })
        .outline()
        .small()
        .disabled(hub.roaming_loading || online_uid.is_none())
        .clicked()
    {
        hub.roaming_loading = true;
        *pending_cmd = Some((
            online_uid,
            IcaCommand::SocketApiCall {
                event: "getRoamingStamp".into(),
                args: vec![json!(false)],
                expect_ack: true,
            },
        ));
    }

    if let Some(notice) = &hub.notice {
        ui.text(notice).text_sm().muted();
    }

    let items = if is_online_search {
        &hub.online_results
    } else {
        &hub.roaming
    };
    if items.is_empty() {
        ui.text("暂无结果").text_sm().muted();
        return false;
    }
    ui.scroll().w_fill().h(170).children(|ui| {
        ui.flow().gap(6).children(|ui| {
            for (i, item) in items.iter().enumerate() {
                ui.key(("remote-sticker", is_online_search, i), |ui| {
                    ui.row()
                        .bg_muted()
                        .rounded_md()
                        .p(4)
                        .gap(4)
                        .items_center()
                        .children(|ui| {
                            if let Some(bitmap) = &item.thumb {
                                let (w, h) = bitmap.size();
                                let scale = 32.0 / w.max(h).max(1) as f32;
                                ui.image(bitmap).size(w as f32 * scale, h as f32 * scale);
                            }
                            if let Some(bytes) = &item.bytes {
                                if ui.button("发送").small().primary().clicked() {
                                    attach_bytes = Some(bytes.clone());
                                }
                                if ui.button("存本地").small().ghost().clicked() {
                                    save_bytes = Some((format!("remote-{i}.png"), bytes.clone()));
                                }
                            } else if ui
                                .button(if item.loading {
                                    "加载…".to_owned()
                                } else {
                                    format!("载入 #{}", i + 1)
                                })
                                .small()
                                .outline()
                                .disabled(item.loading)
                                .clicked()
                            {
                                download_url = Some(item.url.clone());
                            }
                        });
                });
            }
        });
    });

    if let Some(url) = download_url {
        hub.fetch_remote(ui, &url);
    }
    if let Some(bytes) = attach_bytes {
        let res = draft.attachments.append(std::iter::once(Ok(bytes)));
        attached = res.is_ok();
        draft.attached(ui, res);
    }
    if let Some((name, bytes)) = save_bytes {
        hub.ensure_loaded();
        if let Some(root) = hub.dir.clone().or_else(stickers_dir) {
            let _ = fs::create_dir_all(&root);
            if fs::write(root.join(name), &bytes).is_ok() {
                hub.reload();
                hub.notice = Some("已导入本地贴图".into());
            }
        }
    }
    attached
}
