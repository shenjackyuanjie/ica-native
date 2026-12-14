//! QQ 收藏与闪传的只读浏览。
//!
//! 查询只发给发起它的账号：换账号或关闭窗口时丢弃回执接收端，迟到的回包不会填进
//! 新账号的列表。收藏正文与闪传目录只按纯文本显示，不执行 HTML、不打开外链、不下载。

use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use tokio::sync::oneshot::{self, error::TryRecvError};

/// 单页条数，与本体收藏列表请求一致。
const PAGE_SIZE: usize = 30;
/// 收藏夹仍在同步删除时 Bridge 返回的状态码，表示还有下一页。
const SYNCING: u32 = 215_000;
/// 闪传文件集 ID 的长度上限，超出视为无效输入。
const MAX_FILESET_ID: usize = 2048;

/// 收藏条目。列表与详情共用同一形状。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Favorite {
    #[serde(default)]
    pub cid: String,
    pub status: Option<u32>,
    #[serde(rename = "type")]
    pub kind: Option<u32>,
    pub star_mark: Option<bool>,
    #[serde(default)]
    pub summary: Value,
    /// 发送者；协议里数字 QQ 与群名分别放在不同字段。
    pub author: Option<Author>,
}

/// 收藏的发送者信息，搜索时按可读文本拼接。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Author {
    pub num_id: Option<Value>,
    pub str_id: Option<String>,
    pub group_name: Option<String>,
}

impl Author {
    /// 数字 QQ、字符串 ID 与群名拼成可搜索文本；空字段跳过。
    pub fn text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        match &self.num_id {
            Some(Value::String(text)) if !text.trim().is_empty() => {
                parts.push(text.trim().to_owned());
            }
            Some(Value::Number(number)) => parts.push(number.to_string()),
            _ => {}
        }
        for text in [&self.str_id, &self.group_name].into_iter().flatten() {
            if !text.trim().is_empty() {
                parts.push(text.trim().to_owned());
            }
        }
        parts.join(" ")
    }
}

/// 收藏列表的类型筛选；只作用于已加载条目。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FavoriteFilter {
    #[default]
    All,
    Text,
    Image,
    Audio,
    Video,
    File,
}

impl FavoriteFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Text => "文字",
            Self::Image => "图片",
            Self::Audio => "语音",
            Self::Video => "视频",
            Self::File => "文件",
        }
    }

    /// 按收藏条目已有的 `type` 字段判断：1 文本、3 图片、4/9 语音、5 视频、6 文件。
    pub fn accepts(self, kind: Option<u32>) -> bool {
        match self {
            Self::All => true,
            Self::Text => kind == Some(1),
            Self::Image => kind == Some(3),
            Self::Audio => matches!(kind, Some(4 | 9)),
            Self::Video => kind == Some(5),
            Self::File => kind == Some(6),
        }
    }
}

impl Favorite {
    /// 删除标记（`status != 1`）与空 `cid` 都不显示。
    pub fn visible(&self) -> bool {
        !self.cid.is_empty() && self.status.is_none_or(|status| status == 1)
    }

    /// 不同类型把摘要放在不同字段；都没有时给出占位。
    pub fn summary_text(&self) -> &str {
        [
            "/text_summary/brief",
            "/link_summary/title",
            "/link_summary/brief",
            "/gallery_summary/notes",
            "/audio_summary/note",
            "/video_summary/title",
            "/file_summary/file_info/name",
            "/location_summary/name",
            "/rich_media_summary/title",
            "/rich_media_summary/brief",
        ]
        .iter()
        .find_map(|path| {
            self.summary
                .pointer(path)
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
        })
        .unwrap_or("（无摘要）")
    }

    /// 发送者的可读文本；协议没给时为空串。
    pub fn author_text(&self) -> String {
        self.author.as_ref().map_or_else(String::new, Author::text)
    }

    /// 关键词命中摘要、发送者或类型名，再叠加类型筛选；空关键词视为全部命中。
    pub fn matches(&self, filter: FavoriteFilter, query: &str) -> bool {
        if !filter.accepts(self.kind) {
            return false;
        }
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let haystack = format!(
            "{} {} {}",
            self.summary_text(),
            self.author_text(),
            self.kind_text()
        )
        .to_lowercase();
        haystack.contains(&query)
    }

    pub fn kind_text(&self) -> &'static str {
        match self.kind {
            Some(1) => "文本",
            Some(2) => "链接",
            Some(3) => "图片",
            Some(4 | 9) => "语音",
            Some(5) => "视频",
            Some(6) => "文件",
            Some(7) => "位置",
            Some(8) => "富媒体",
            _ => "其他",
        }
    }
}

#[derive(Default, Deserialize)]
pub struct FavoritePage {
    /// 空收藏夹有时省略重复字段；按空页处理。
    #[serde(default)]
    pub collection_list: Vec<Favorite>,
    pub total_count: Option<usize>,
    pub result: Option<u32>,
}

#[derive(Deserialize)]
pub struct Detail {
    pub collection: Favorite,
    #[serde(default)]
    pub content: Value,
}

impl Detail {
    /// 只取纯文本正文；图片、链接等一律不展开。
    pub fn text(&self) -> Option<&str> {
        self.content
            .pointer("/text_content/data")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct FlashEntry {
    pub name: String,
    pub cli_fileid: String,
    pub is_dir: bool,
    #[serde(default)]
    pub file_size: Value,
    /// 其余协议字段（`physical`、`sha1` 等）原样保留，申请下载地址时回传。
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl FlashEntry {
    /// 回传给 `urls` 的条目形状：保留协议原文，`physical.id` 这类字段不能丢。
    pub fn wire_value(&self) -> Value {
        let mut object = self.extra.clone();
        object.insert("name".into(), json!(self.name));
        object.insert("cli_fileid".into(), json!(self.cli_fileid));
        object.insert("is_dir".into(), json!(self.is_dir));
        object.insert("file_size".into(), self.file_size.clone());
        Value::Object(object)
    }

    /// 大小可能是数字或数字字符串；取不到就不显示。
    pub fn size_text(&self) -> String {
        let bytes = self
            .file_size
            .as_u64()
            .or_else(|| self.file_size.as_str()?.trim().parse().ok());
        bytes.map_or_else(String::new, |bytes| format!(" · {bytes} 字节"))
    }
}

/// `urls` 回包里的一个可下载文件。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct FlashDownload {
    /// 文件集内的相对路径，用于取文件名。
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub size: Value,
}

/// 一次闪传下载的目标：发起时的账号与用户选的保存目录。
///
/// `owner.account` 是派发命令用的账号序号，`owner.uin` 用来识别登录代际；
/// 入队前必须按它复核，不能拿当前选中的账号顶替。
#[derive(Clone, Debug)]
pub struct FlashTarget {
    pub owner: Owner,
    pub folder: PathBuf,
}

impl FlashDownload {
    /// 落盘文件名取相对路径最后一段；没有名字时给占位，避免写成空文件。
    pub fn file_name(&self) -> String {
        let name = self.path.rsplit('/').next().unwrap_or_default().trim();
        if name.is_empty() {
            "闪传文件".into()
        } else {
            name.to_owned()
        }
    }

    /// 大小可能是数字或数字字符串。
    pub fn bytes(&self) -> Option<i64> {
        self.size
            .as_i64()
            .or_else(|| self.size.as_str()?.trim().parse().ok())
    }

    pub fn ready(&self) -> bool {
        !self.url.trim().is_empty()
    }
}

/// 一次只读查询。
#[derive(Clone, Debug)]
pub enum Query {
    Favorites(usize),
    Detail(String),
    Resolve(String),
    Directory {
        id: String,
        folders: Vec<(String, String)>,
    },
    /// 为选中的文件或目录申请下载地址；`files` 用列表回包的原始条目。
    FlashUrls {
        id: String,
        files: Vec<Value>,
        prefix: String,
    },
}

impl Query {
    /// 按现有协议支持范围构造请求：收藏 `list`/`get`，闪传 `resolve`/`list`。
    pub fn request(&self) -> (&'static str, Value) {
        match self {
            Self::Favorites(offset) => (
                "favoritesRequest",
                json!({"action":"list","options":{
                    "page_size": PAGE_SIZE, "start_pos": offset
                }}),
            ),
            Self::Detail(cid) => ("favoritesRequest", json!({"action":"get","cid":cid})),
            Self::Resolve(input) => (
                "flashTransferRequest",
                json!({"action":"resolve","input":input}),
            ),
            Self::Directory { id, folders } => (
                "flashTransferRequest",
                json!({
                    "action":"list",
                    "fileset_id":id,
                    "parent_id": folders.last().map_or("", |(id, _)| id.as_str()),
                }),
            ),
            Self::FlashUrls { id, files, prefix } => (
                "flashTransferRequest",
                json!({
                    "action":"urls",
                    "fileset_id":id,
                    "files":files,
                    "prefix":prefix,
                }),
            ),
        }
    }
}

/// 查询归属：账号序号决定派发通道，登录 UIN 用于识别登录代际变化。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    pub account: usize,
    pub uin: i64,
}

/// 在途查询只绑定发起它的账号。
pub struct Pending {
    owner: Owner,
    query: Query,
    rx: oneshot::Receiver<Result<Value, String>>,
}

#[derive(Default)]
pub struct Browser {
    owner: Option<Owner>,
    pending: Option<Pending>,
    pub favorites: Vec<Favorite>,
    pub next_offset: usize,
    pub has_more: bool,
    last_page_ids: Vec<String>,
    pub detail: Option<Detail>,
    pub selected: Option<String>,
    pub input: String,
    pub fileset: Option<String>,
    pub folders: Vec<(String, String)>,
    pub files: Vec<FlashEntry>,
    /// 收藏检索与类型筛选，只作用于已加载条目。
    pub query: String,
    pub filter: FavoriteFilter,
    /// 已选好的闪传目标（账号 + 目录）；`urls` 回包到达后按它入队。
    pub target: Option<FlashTarget>,
    /// 一次 `urls` 回包带来的待入队文件。
    pub downloads: Vec<FlashDownload>,
    /// 保存目录对话框的稳定键。
    pub next_download: u64,
    pub error: Option<String>,
    pub note: Option<String>,
}

impl Browser {
    /// 换账号（含重新登录）时整体丢弃，避免旧回执写进新账号。
    pub fn rebind(&mut self, owner: Option<Owner>) {
        if self.owner != owner {
            *self = Self {
                owner,
                ..Self::default()
            };
        }
    }

    pub fn owner(&self) -> Option<Owner> {
        self.owner
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    /// 已加载条目里命中当前关键词与类型筛选的部分；不改变分页游标。
    pub fn visible(&self) -> impl Iterator<Item = &Favorite> {
        self.favorites
            .iter()
            .filter(|favorite| favorite.matches(self.filter, &self.query))
    }

    pub fn visible_count(&self) -> usize {
        self.visible().count()
    }

    /// 是否有筛选条件生效，用于区分「还没加载」与「没有命中」。
    pub fn filtering(&self) -> bool {
        !self.query.trim().is_empty() || self.filter != FavoriteFilter::All
    }

    /// 保存目录对话框的稳定键，每次申请下载自增。
    pub fn next_download_key(&mut self) -> u64 {
        self.next_download += 1;
        self.next_download
    }

    /// 取走本批待入队文件；调用方负责选目录并入队。
    pub fn take_downloads(&mut self) -> Vec<FlashDownload> {
        std::mem::take(&mut self.downloads)
    }

    /// 把 `urls` 回包转成待下载队列；缺下载地址的条目计入失败并说明数量。
    pub fn accept_downloads(&mut self, value: Value) -> Result<(), &'static str> {
        let rows = serde_json::from_value::<Vec<FlashDownload>>(value)
            .map_err(|_| "闪传下载地址格式无效")?;
        let mut failed = 0usize;
        for row in rows {
            if row.ready() {
                self.downloads.push(row);
            } else {
                failed += 1;
            }
        }
        let queued = self.downloads.len();
        self.note = Some(if failed == 0 {
            format!("已获取 {queued} 个下载地址")
        } else {
            format!("已获取 {queued} 个下载地址，{failed} 个缺少地址")
        });
        if queued == 0 {
            return Err("这些文件暂时没有可用下载地址");
        }
        Ok(())
    }

    pub fn begin(
        &mut self,
        owner: Owner,
        query: Query,
        rx: oneshot::Receiver<Result<Value, String>>,
    ) {
        self.error = None;
        self.note = None;
        self.pending = Some(Pending { owner, query, rx });
    }

    pub fn fail(&mut self, error: &'static str) {
        self.pending = None;
        self.error = Some(error.to_owned());
    }

    /// 每帧轮询一次；返回后续查询表示需要继续发送（闪传先 resolve 再列目录）。
    pub fn poll(&mut self) -> Option<Query> {
        let mut pending = self.pending.take()?;
        let result = match pending.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                self.pending = Some(pending);
                return None;
            }
            Err(TryRecvError::Closed) => Err("查询通道已关闭，请重新读取".to_owned()),
        };
        // 登录代际已变，回执不属于当前账号。
        if self.owner != Some(pending.owner) {
            self.error = Some("账号已变更，查询结果已丢弃".to_owned());
            return None;
        }
        let accepted = match result {
            Ok(data) => self.accept(pending.query, data).map_err(str::to_owned),
            Err(error) => Err(error),
        };
        match accepted {
            Ok(next) => next,
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    fn accept(&mut self, query: Query, value: Value) -> Result<Option<Query>, &'static str> {
        match query {
            Query::Favorites(offset) => {
                let page = serde_json::from_value::<FavoritePage>(value)
                    .map_err(|_| "收藏列表格式无效")?;
                self.apply_page(offset, page);
            }
            Query::Detail(cid) => {
                let detail =
                    serde_json::from_value::<Detail>(value).map_err(|_| "收藏详情格式无效")?;
                if detail.collection.cid != cid || !detail.collection.visible() {
                    return Err("该收藏已不可用，请刷新列表");
                }
                self.selected = Some(cid);
                self.detail = Some(detail);
            }
            Query::Resolve(_) => {
                let id = value
                    .as_str()
                    .map(str::trim)
                    .filter(|id| !id.is_empty() && id.len() <= MAX_FILESET_ID)
                    .ok_or("闪传文件集 ID 格式无效")?
                    .to_owned();
                self.fileset = Some(id.clone());
                self.folders.clear();
                self.files.clear();
                return Ok(Some(Query::Directory {
                    id,
                    folders: Vec::new(),
                }));
            }
            Query::Directory { id, folders } => {
                let files = serde_json::from_value::<Vec<FlashEntry>>(value)
                    .map_err(|_| "闪传目录格式无效")?;
                self.fileset = Some(id);
                self.folders = folders;
                self.files = files;
            }
            Query::FlashUrls { id, .. } => {
                self.fileset = Some(id);
                self.accept_downloads(value)?;
            }
        }
        Ok(None)
    }

    /// 游标按原始同步记录前进，删除标记也占位置。部分 Bridge 会重复返回同页，
    /// 发现未前进就停止，避免无穷加载或悄悄显示重复数据。
    pub fn apply_page(&mut self, offset: usize, page: FavoritePage) {
        if offset == 0 {
            self.favorites.clear();
            self.detail = None;
            self.selected = None;
            self.last_page_ids.clear();
            self.note = None;
        }
        let len = page.collection_list.len();
        let ids: Vec<String> = page
            .collection_list
            .iter()
            .map(|item| item.cid.clone())
            .collect();
        if offset != 0 && ids == self.last_page_ids {
            self.has_more = false;
            self.note = Some("Bridge 重复返回了上一页，已停止加载".to_owned());
            return;
        }
        self.last_page_ids = ids;
        self.next_offset = offset.saturating_add(len);
        self.has_more = len > 0
            && (page.result == Some(SYNCING)
                || page
                    .total_count
                    .map_or(len == PAGE_SIZE, |total| self.next_offset < total));
        for item in page.collection_list.into_iter().filter(Favorite::visible) {
            match self.favorites.iter_mut().find(|kept| kept.cid == item.cid) {
                Some(kept) => *kept = item,
                None => self.favorites.push(item),
            }
        }
    }

    /// 账号断开时丢掉该账号的在途查询；显示中的数据留给下一次绑定决定。
    pub fn reset(&mut self, account: usize) {
        if self.owner.is_some_and(|owner| owner.account == account) {
            *self = Self::default();
        }
    }
}
