//! QQ 官方表情商城：只允许固定的 Bridge 查询命令和固定 CDN 路径。

mod catalog;

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use cpui::Ui;
use reqwest::{Client, Response, StatusCode, Url, redirect};
use serde_json::{Value, json};

use crate::ica::IcaCommand;
use crate::model::MAX_IMAGE_BYTES;

use super::library::StagedPack;
use super::{StickerHub, next_request_id};
use catalog::{assets, decode_search, pack_url};

pub const SEARCH_EVENT: &str = "sendPacket";
const CDN: &str = "https://i.gtimg.cn";
const MAX_MANIFEST: usize = 2 * 1024 * 1024;
const MAX_PACK_BYTES: usize = 64 * 1024 * 1024;
const MAX_SAFE_ID: u64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackKey {
    pub id: u64,
    pub small: bool,
}

pub struct PackRow {
    pub key: PackKey,
    pub name: String,
}

pub struct SearchPage {
    pub rows: Vec<PackRow>,
    pub next: Option<String>,
}

#[derive(Default)]
pub struct Market {
    pub query: String,
    pub rows: Vec<PackRow>,
    pub notice: Option<String>,
    #[allow(clippy::type_complexity)]
    pending: Option<(u64, String, Option<String>)>,
    last_query: String,
    next: Option<String>,
    unsupported: bool,
    import: Option<Receiver<Result<StagedPack, &'static str>>>,
}

pub enum Query<'a> {
    Number(u64),
    Keyword(&'a str),
}

pub fn classify(input: &str) -> Option<Query<'_>> {
    let input = input.trim();
    if input.is_empty() || input.len() > 256 || input.chars().any(char::is_control) {
        return None;
    }
    if input.bytes().all(|b| b.is_ascii_digit()) {
        return pack_id(input.parse().ok()?).map(Query::Number);
    }
    Some(Query::Keyword(input))
}

fn pack_id(id: u64) -> Option<u64> {
    (id > 0 && id <= MAX_SAFE_ID).then_some(id)
}

impl Market {
    pub fn request(&mut self, more: bool, online: bool) -> Option<IcaCommand> {
        if self.pending.is_some() || self.import.is_some() {
            return None;
        }
        let (keyword, cursor) = if more {
            (self.last_query.as_str(), Some(self.next.as_deref()?))
        } else {
            match classify(&self.query) {
                Some(Query::Number(id)) => {
                    self.rows = vec![PackRow {
                        key: PackKey { id, small: false },
                        name: format!("表情包 #{id}"),
                    }];
                    self.next = None;
                    self.notice = None;
                    return None;
                }
                Some(Query::Keyword(word)) => (word, None),
                None => {
                    self.notice = Some("请输入有效的关键词或正整数表情包编号".into());
                    return None;
                }
            }
        };
        if !online || self.unsupported {
            self.notice = Some("当前 Bridge 不支持关键词查询，可按编号导入表情包".into());
            return None;
        }
        let request_id = next_request_id();
        let body = json!({
            "platformId": 2,
            "query_str": keyword,
            "version": "9.0.81",
            "page_session": cursor.unwrap_or_default(),
            "not_need_emojilist": false,
            "login_sig": {"appid": 338, "pskey": ""}
        });
        self.pending = Some((request_id, keyword.to_owned(), cursor.map(str::to_owned)));
        self.notice = None;
        Some(IcaCommand::SocketApiCallTracked {
            request_id,
            event: SEARCH_EVENT.into(),
            expect_ack: true,
            args: vec![
                json!("Uni"),
                json!("OidbSvcTrpcJsapiTcp.0x94c3_0"),
                json!({"3": body.to_string()}),
            ],
        })
    }

    pub fn reply(&mut self, id: u64, result: Result<&Value, ()>) {
        if self
            .pending
            .as_ref()
            .is_none_or(|(wanted, ..)| *wanted != id)
        {
            return;
        }
        let Some((_, keyword, cursor)) = self.pending.take() else {
            return;
        };
        let page = match result {
            Ok(ack)
                if ack
                    .as_array()
                    .is_some_and(|a| a.is_empty() || a == &[Value::Null]) =>
            {
                self.unsupported = true;
                self.notice = Some("当前 Bridge 适配器不支持关键词查询，可按编号导入".into());
                return;
            }
            Ok(ack) => decode_search(ack),
            Err(()) => Err("商城查询未完成，请稍后手动重试"),
        };
        match page {
            Ok(page) => {
                if cursor.is_none() {
                    self.rows.clear();
                }
                for row in page.rows {
                    if !self.rows.iter().any(|entry| entry.key == row.key) {
                        self.rows.push(row);
                    }
                }
                self.last_query = keyword;
                self.next = page.next.filter(|next| Some(next) != cursor.as_ref());
                if self.rows.is_empty() {
                    self.notice = Some("未找到匹配的表情包".into());
                }
            }
            Err(e) => self.notice = Some(e.into()),
        }
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.import.is_some()
    }

    pub fn has_next(&self) -> bool {
        self.next.is_some()
    }

    pub fn start_import(&mut self, ui: &Ui<'_>, root: std::path::PathBuf, key: PackKey) {
        if self.busy() {
            return;
        }
        let waker = ui.waker();
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("ica-sticker-market".into())
            .spawn(move || {
                let _ = tx.send(download_pack(&root, key));
                waker.wake();
            }) {
            Ok(_) => {
                self.import = Some(rx);
                self.notice = Some("正在下载整包，完成后才会加入贴图库…".into());
            }
            Err(_) => self.notice = Some("无法启动表情包下载".into()),
        }
    }
}

impl StickerHub {
    pub fn poll_market(&mut self) {
        let Some(rx) = &self.market.import else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("表情包下载中断"),
        };
        self.market.import = None;
        self.market.notice = Some(match result.and_then(|pack| pack.publish()) {
            Ok((category, count)) => {
                self.selected_category = category.clone();
                self.library_changed();
                format!("已导入 {count} 张表情到「{category}」")
            }
            Err(reason) => format!("未导入表情包：{reason}"),
        });
    }
}

fn download_pack(root: &std::path::Path, key: PackKey) -> Result<StagedPack, &'static str> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "无法启动商城下载")?;
    runtime.block_on(async {
        let client = Client::builder()
            .redirect(redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| "无法启动商城下载")?;
        let mut key = key;
        let mut response = fetch(&client, &pack_url(key)).await?;
        if response.status() == StatusCode::NOT_FOUND && !key.small {
            key.small = true;
            response = fetch(&client, &pack_url(key)).await?;
        }
        if response.status() == StatusCode::NOT_FOUND {
            return Err("此编号没有可用的表情包");
        }
        let data = bounded(response, MAX_MANIFEST).await?;
        let manifest: Value = serde_json::from_slice(&data).map_err(|_| "商城清单无效")?;
        let files = assets(key, &manifest)?;
        let mut stage = StagedPack::new(root, key, files.len())?;
        let mut remaining = MAX_PACK_BYTES;
        for (name, url) in files {
            let bytes =
                bounded(fetch(&client, &url).await?, remaining.min(MAX_IMAGE_BYTES)).await?;
            remaining -= bytes.len();
            stage.add(&name, &bytes)?;
        }
        Ok(stage)
    })
}

async fn fetch(client: &Client, address: &str) -> Result<Response, &'static str> {
    let url = Url::parse(address).map_err(|_| "商城资源地址无效")?;
    if url.scheme() != "https"
        || url.host_str() != Some("i.gtimg.cn")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("不是 QQ 官方商城资源");
    }
    client.get(url).send().await.map_err(|_| "商城资源下载失败")
}

pub async fn bounded(mut response: Response, limit: usize) -> Result<Vec<u8>, &'static str> {
    if !response.status().is_success() {
        return Err("服务未返回资源");
    }
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err("资源体积超限");
    }
    let mut result = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "读取资源失败")? {
        if chunk.len() > limit - result.len() {
            return Err("资源体积超限");
        }
        result.extend_from_slice(&chunk);
    }
    Ok(result)
}
