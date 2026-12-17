//! Bridge 双向同步与远程贴图下载：结果只写回本账号的贴图状态。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use cpui::Ui;
use serde_json::{Value, json};

use crate::chat::composer::stickers::{RemoteSticker, StickerHub, make_thumb, stickers_dir};
use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::{Chat, MAX_IMAGE_BYTES};

impl StickerHub {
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

    pub fn fetch_remote(&mut self, ui: &Ui<'_>, url: &str) {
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
        let host = reqwest::Url::parse(&url_owned)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown".into());
        let worker_host = host.clone();
        let spawned = std::thread::Builder::new()
            .name("ica-native-sticker-dl".into())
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
                match &res {
                    Ok(bytes) => tracing::debug!(
                        host = %worker_host,
                        bytes = bytes.len(),
                        "表情图片下载完成"
                    ),
                    Err(error) => {
                        tracing::warn!(host = %worker_host, error = %error, "表情图片下载失败");
                    }
                }
                let _ = tx.send((url_owned, res));
                waker.wake();
            });
        if let Err(error) = spawned {
            tracing::error!(host = %host, error = %error, "无法启动表情下载线程");
        }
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
                    let _ = chat.dispatch_account(
                        acc,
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
        .map_or_default(|arr| {
            arr.iter()
                .filter_map(|f| {
                    let p = f.get("path").and_then(Value::as_str)?;
                    let sha = f.get("sha256").and_then(Value::as_str).unwrap_or_default();
                    Some((p.to_owned(), sha.to_owned()))
                })
                .collect()
        });
    let remote_dirs: HashSet<String> = manifest
        .get("dirs")
        .and_then(Value::as_array)
        .map_or_default(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });

    let missing_dirs: Vec<String> = hub
        .categories
        .iter()
        .filter(|c| !remote_dirs.contains(*c))
        .cloned()
        .collect();
    if !missing_dirs.is_empty() {
        let _ = chat.dispatch_account(
            account,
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
        .name("ica-native-sticker-sync".into())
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
