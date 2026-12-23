//! QQ 收藏与闪传的浏览。
//!
//! 查询与写操作都只发给发起它的账号：换账号或关闭窗口时丢弃回执接收端，迟到的回包不会填进
//! 新账号的列表。收藏正文只按纯文本显示，不执行 HTML、不打开外链；闪传下载按用户选的目录落盘。

pub mod favorites;
pub mod flash_thumbnail;

use self::favorites::{Catalog, FavoriteWrite};
use self::flash_thumbnail::Thumbnails;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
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
    pub custom_group_id: Option<u32>,
    pub collect_time: Option<Value>,
    pub create_time: Option<Value>,
    pub modify_time: Option<Value>,
    pub sequence: Option<Value>,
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
    Link,
    Image,
    Audio,
    Video,
    File,
    Location,
    Rich,
}

impl FavoriteFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Text => "文字",
            Self::Link => "链接",
            Self::Image => "图片",
            Self::Audio => "语音",
            Self::Video => "视频",
            Self::File => "文件",
            Self::Location => "位置",
            Self::Rich => "富媒体",
        }
    }

    /// 按收藏条目已有的 `type` 字段判断：1 文本、3 图片、4/9 语音、5 视频、6 文件。
    pub fn accepts(self, kind: Option<u32>) -> bool {
        match self {
            Self::All => true,
            Self::Text => kind == Some(1),
            Self::Link => kind == Some(2),
            Self::Image => kind == Some(3),
            Self::Audio => matches!(kind, Some(4 | 9)),
            Self::Video => kind == Some(5),
            Self::File => kind == Some(6),
            Self::Location => kind == Some(7),
            Self::Rich => kind == Some(8),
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
        if !filter.accepts(self.display_kind()) {
            return false;
        }
        if query.is_empty() {
            return true;
        }
        let mut fields = vec![self.cid.as_str(), self.kind_text()];
        for path in [
            "/text_summary/brief",
            "/link_summary/title",
            "/link_summary/brief",
            "/link_summary/uri",
            "/gallery_summary/notes",
            "/audio_summary/note",
            "/audio_summary/stt",
            "/video_summary/title",
            "/file_summary/file_info/name",
            "/location_summary/name",
            "/location_summary/address",
            "/rich_media_summary/title",
            "/rich_media_summary/sub_title",
            "/rich_media_summary/brief",
            "/rich_media_summary/original_uri",
        ] {
            fields.extend(self.summary.pointer(path).and_then(Value::as_str));
        }
        let author = self.author_text();
        fields.push(&author);
        fields.join(" ").to_lowercase().contains(query)
    }

    /// 富媒体是协议容器；按 Electron 规则优先归入链接，其次按缩略图归入图片。
    pub fn display_kind(&self) -> Option<u32> {
        if self.kind != Some(8) {
            return self.kind;
        }
        if ["/link_summary/uri", "/rich_media_summary/original_uri"]
            .into_iter()
            .any(|path| {
                self.summary
                    .pointer(path)
                    .and_then(Value::as_str)
                    .is_some_and(|url| web_url(url.trim()))
            })
        {
            return Some(2);
        }
        if [
            "/gallery_summary/pic_list",
            "/rich_media_summary/pic_list",
            "/link_summary/pic_list",
        ]
        .into_iter()
        .any(|path| {
            self.summary
                .pointer(path)
                .and_then(Value::as_array)
                .is_some_and(|pictures| !pictures.is_empty())
        }) {
            return Some(3);
        }
        self.kind
    }

    pub fn kind_text(&self) -> &'static str {
        match self.display_kind() {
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

/// 新建收藏可用的三种类型，与协议 `FavoriteInput.type` 一一对应。
///
/// 图片、语音、视频、文件与位置收藏由 QQ 客户端生成，`addFavorite` 只接受这三种。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DraftKind {
    #[default]
    Text,
    Link,
    Rich,
}

impl DraftKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "文本",
            Self::Link => "链接",
            Self::Rich => "HTML 笔记",
        }
    }

    /// 协议里的类型名。
    pub fn wire(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Link => "link",
            Self::Rich => "rich",
        }
    }
}

/// 标题与摘要的字数上限，与 Electron 编辑器的输入限制一致。
pub const TITLE_MAX: usize = 200;
pub const BRIEF_MAX: usize = 500;
/// 链接长度上限：挡住明显异常的输入，真正的合法性交给 URL 解析。
const URL_MAX: usize = 2048;

/// 新建收藏的表单草稿；按类型只提交对应字段，提交前做与 Electron 相同的校验。
/// 草稿可比较：提交时留快照，回执只作用于仍是该快照的草稿。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FavoriteDraft {
    pub kind: DraftKind,
    pub group: u32,
    pub title: String,
    pub url: String,
    pub text: String,
    pub html: String,
    pub brief: String,
}

impl FavoriteDraft {
    /// 生成 `favoritesRequest {action:"add"}` 的完整请求体；校验不过给出可读原因。
    pub fn request(&self) -> Result<Value, &'static str> {
        let mut favorite = Map::new();
        favorite.insert("type".into(), json!(self.kind.wire()));
        favorite.insert("custom_group_id".into(), json!(self.group));
        match self.kind {
            DraftKind::Text => {
                if self.text.trim().is_empty() {
                    return Err("请输入正文");
                }
                favorite.insert("text".into(), json!(self.text));
            }
            DraftKind::Link => {
                let url = self.url.trim();
                if !web_url(url) {
                    return Err("请输入有效的 HTTP 或 HTTPS 链接");
                }
                favorite.insert("url".into(), json!(url));
            }
            DraftKind::Rich => {
                if self.html.trim().is_empty() {
                    return Err("请输入 HTML 正文");
                }
                favorite.insert("html".into(), json!(self.html));
            }
        }
        if self.kind != DraftKind::Text {
            let title = self.title.trim();
            let brief = self.brief.trim();
            if title.chars().count() > TITLE_MAX {
                return Err("标题过长，请控制在 200 字以内");
            }
            if brief.chars().count() > BRIEF_MAX {
                return Err("摘要过长，请控制在 500 字以内");
            }
            favorite.insert("title".into(), json!(title));
            favorite.insert("brief".into(), json!(brief));
        }
        Ok(json!({"action": "add", "favorite": Value::Object(favorite)}))
    }
}

/// 与 Electron 的 `safeFavoriteUrl` 同一口径：只接受带主机名的 HTTP/HTTPS 链接，拒绝内嵌账号密码。
fn web_url(value: &str) -> bool {
    if value.is_empty() || value.len() > URL_MAX {
        return false;
    }
    reqwest::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

#[derive(Default, Deserialize)]
pub struct FavoritePage {
    /// 空收藏夹有时省略重复字段；按空页处理。
    #[serde(default)]
    pub collection_list: Vec<Favorite>,
    pub total_count: Option<usize>,
    pub result: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Detail {
    pub collection: Favorite,
    #[serde(default)]
    pub content: Value,
    /// HTML 笔记的源码正文；原样保存，不在客户端渲染。
    #[serde(default)]
    pub html: Option<String>,
}

impl Detail {
    /// 只取纯文本正文；图片、链接等一律不展开。
    pub fn text(&self) -> Option<&str> {
        self.content
            .pointer("/text_content/data")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
    }

    /// HTML 笔记的源码；只作为纯文本展示与复制，不解析标签、不执行脚本。
    pub fn html_source(&self) -> Option<&str> {
        self.html
            .as_deref()
            .map(str::trim)
            .filter(|html| !html.is_empty())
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
    /// `GetFileList` 的目录回包使用图片分类 26；旧回包缺分类时也识别常见图片后缀。
    pub fn is_image(&self) -> bool {
        !self.is_dir
            && (self.extra.get("file_type").and_then(Value::as_u64) == Some(26)
                || self.name.rsplit_once('.').is_some_and(|(_, ext)| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif"
                    )
                }))
    }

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
    pub fn bytes(&self) -> Option<u64> {
        self.file_size
            .as_u64()
            .or_else(|| self.file_size.as_str()?.trim().parse().ok())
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

/// 一次资源请求；收藏新增使用独立的表单回执。
#[derive(Clone, Debug)]
pub enum Query {
    Favorites(usize),
    Detail(String),
    FavoriteGroups,
    FavoriteWrite(FavoriteWrite),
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
            Self::FavoriteGroups => ("favoritesRequest", json!({"action":"groups"})),
            Self::FavoriteWrite(action) => ("favoritesRequest", action.request()),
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Owner {
    pub account: usize,
    pub uin: i64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Binding {
    Online(Owner),
    Waiting(Owner),
}

/// 在途查询只绑定发起它的账号。
pub struct Pending {
    owner: Owner,
    query: Query,
    rx: oneshot::Receiver<Result<Value, String>>,
}

/// 新建表单的在途请求：换号、断线即作废。
pub struct MutationPending {
    owner: Owner,
    snapshot: FavoriteDraft,
    rx: oneshot::Receiver<Result<Value, String>>,
}

#[derive(Default)]
pub struct Browser {
    binding: Option<Binding>,
    pending: Option<Pending>,
    pub favorites: Vec<Favorite>,
    pub next_offset: usize,
    pub has_more: bool,
    seen_pages: HashSet<Vec<PageRecord>>,
    pub catalog: Catalog,
    pub detail: Option<Detail>,
    pub selected: Option<String>,
    pub input: String,
    pub fileset: Option<String>,
    pub folders: Vec<(String, String)>,
    pub files: Vec<FlashEntry>,
    pub flash_thumbnails: Thumbnails,
    /// 收藏检索与类型筛选，只作用于已加载条目。
    pub query: String,
    pub filter: FavoriteFilter,
    /// 已选好的闪传目标（账号 + 目录）；`urls` 回包到达后按它入队。
    pub target: Option<FlashTarget>,
    /// 一次 `urls` 回包带来的待入队文件。
    pub downloads: Vec<FlashDownload>,
    mutation: Option<MutationPending>,
    /// 新建收藏表单：是否展开、草稿与校验提示。
    pub composing: bool,
    pub draft: FavoriteDraft,
    pub form_error: Option<String>,
    /// 删除确认是否展开（针对当前选中的条目）。
    pub confirm_delete: bool,
    /// 首页刷新完成后要选中的收藏编号（新建成功后）。
    pending_select: Option<String>,
    /// 下一次首页刷新时要恢复的状态提示（写操作的结果）。
    pending_notice: Option<String>,
    pub error: Option<String>,
    pub note: Option<String>,
}

/// 同编号同状态的同步记录仍可能含更新；版本字段也相同才判为重复页。
#[derive(Hash, PartialEq, Eq)]
struct PageRecord {
    cid: String,
    status: Option<u32>,
    modified: Option<u64>,
    sequence: Option<u64>,
}

impl Browser {
    /// 换账号（含重新登录）时整体丢弃，避免旧回执写进新账号。
    pub fn rebind(&mut self, owner: Option<Owner>) {
        self.bind(owner.map(Binding::Online));
    }

    pub fn wait_for_reconnect(&mut self, owner: Option<Owner>) {
        self.bind(owner.map(Binding::Waiting));
    }

    fn bind(&mut self, binding: Option<Binding>) {
        if self.binding != binding {
            *self = Self {
                binding,
                ..Self::default()
            };
        }
    }

    /// 控件身份也要区分等待重连的账号，但不向视图暴露未确认的登录信息。
    pub fn input_scope(&self) -> impl std::hash::Hash + use<> {
        self.binding
    }

    pub fn owner(&self) -> Option<Owner> {
        match self.binding {
            Some(Binding::Online(owner)) => Some(owner),
            _ => None,
        }
    }

    /// 只有同序号且已确认同一 UIN 才恢复。返回 true 只表示这一次刚恢复。
    pub fn resume(&mut self, connected_uid: impl FnOnce(usize) -> Option<i64>) -> bool {
        let Some(Binding::Waiting(owner)) = self.binding else {
            return false;
        };
        if let Some(uin) = connected_uid(owner.account) {
            if uin == owner.uin {
                self.binding = Some(Binding::Online(owner));
                self.error = None;
                return true;
            }
            *self = Self::default();
        }
        false
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    /// 是否有收藏写操作在途；在途期间禁用会改列表的操作。
    pub fn mutating(&self) -> bool {
        self.mutation.is_some()
            || self
                .pending
                .as_ref()
                .is_some_and(|p| matches!(p.query, Query::FavoriteWrite(_)))
    }

    /// 发起新增：记下账号与回执槽，Bridge 返回新收藏编号后再刷新列表。
    pub fn begin_add(
        &mut self,
        owner: Owner,
        rx: oneshot::Receiver<Result<Value, String>>,
    ) -> Result<(), &'static str> {
        if self.pending.is_some() || self.mutation.is_some() {
            return Err("正在处理上一个请求，请稍候");
        }
        self.error = None;
        self.form_error = None;
        self.mutation = Some(MutationPending {
            owner,
            snapshot: self.draft.clone(),
            rx,
        });
        Ok(())
    }

    /// 写操作没能派发，保留草稿并给出原因。
    pub fn reject_mutation(&mut self, error: &str) {
        if self.mutation.take().is_some() {
            self.form_error = Some(error.to_owned());
        }
    }

    /// 打开新建表单：从空草稿开始。
    pub fn open_composer(&mut self) {
        self.composing = true;
        self.form_error = None;
        self.draft = FavoriteDraft {
            group: self.catalog.group.id().unwrap_or_default(),
            ..FavoriteDraft::default()
        };
    }

    /// 放弃草稿并收起表单；不改在途写操作，其回执会因草稿快照不一致而不动新内容。
    pub fn discard_draft(&mut self) {
        self.composing = false;
        self.form_error = None;
        self.draft = FavoriteDraft::default();
    }

    /// 本地匹配和排序只对覆盖到的条目生效，不改变服务端游标。
    pub fn visible(&self) -> Vec<&Favorite> {
        let query = self.query.trim().to_lowercase();
        let mut matches: Vec<_> = self
            .favorites
            .iter()
            .filter(|item| self.catalog.group.accepts(item) && item.matches(self.filter, &query))
            .collect();
        matches.sort_by_key(|item| {
            let time = favorites::time(item);
            let time_key = match self.catalog.order {
                favorites::TimeOrder::Newest => u64::MAX - time.unwrap_or_default(),
                favorites::TimeOrder::Oldest => time.unwrap_or_default(),
            };
            (time.is_none(), time_key)
        });
        matches
    }

    /// 取走本批待入队文件；调用方负责选目录并入队。
    pub fn take_downloads(&mut self) -> Vec<FlashDownload> {
        std::mem::take(&mut self.downloads)
    }

    /// 即便没有地址也保留文件行，交给传输队列记录每项的失败原因。
    pub fn accept_downloads(&mut self, value: Value) -> Result<(), &'static str> {
        let rows = serde_json::from_value::<Vec<FlashDownload>>(value)
            .map_err(|_| "闪传下载地址格式无效")?;
        let queued = rows.iter().filter(|row| row.ready()).count();
        let failed = rows.len() - queued;
        self.downloads = rows;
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
        if matches!(query, Query::Favorites(0) | Query::FavoriteWrite(_)) {
            self.note = None;
        }
        self.pending = Some(Pending { owner, query, rx });
    }

    pub fn fail(&mut self, error: &'static str) {
        self.pending = None;
        // 写操作后的刷新没能发出：紧跟着的创建/删除提示也不再适用。
        self.pending_notice = None;
        self.pending_select = None;
        self.error = Some(error.to_owned());
    }

    /// 每帧轮询一次；返回后续查询表示需要继续发送（闪传先 resolve 再列目录，写操作完成后刷新首页）。
    pub fn poll(&mut self) -> Option<Query> {
        if let Some(next) = self.poll_read() {
            return Some(next);
        }
        self.poll_mutation()
    }

    fn poll_read(&mut self) -> Option<Query> {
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
        if self.owner() != Some(pending.owner) {
            self.error = Some("账号已变更，查询结果已丢弃".to_owned());
            return None;
        }
        let query = pending.query;
        if let Query::FavoriteWrite(write) = query {
            return self.write_result(write, result);
        }
        let list = matches!(query, Query::Favorites(_));
        let groups = matches!(query, Query::FavoriteGroups);
        let detail = matches!(query, Query::Detail(_));
        match result.and_then(|value| self.accept(query, value).map_err(str::to_owned)) {
            Ok(next) => next,
            Err(error) => {
                if list {
                    self.stop_scan();
                    self.catalog.coverage =
                        favorites::Coverage::Interrupted("收藏列表读取失败，覆盖不完整");
                    if let Some(notice) = self.pending_notice.take() {
                        self.note = Some(notice);
                    }
                    self.pending_select = None;
                }
                if groups {
                    self.catalog.groups_loaded = false;
                    self.catalog.group_error = Some(favorites::bridge_error(error));
                } else {
                    self.error = Some(if list || detail {
                        favorites::bridge_error(error)
                    } else {
                        error
                    });
                }
                None
            }
        }
    }

    /// 只有与提交快照一致的表单才由新建回执收起。
    fn poll_mutation(&mut self) -> Option<Query> {
        let mut pending = self.mutation.take()?;
        let result = match pending.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                self.mutation = Some(pending);
                return None;
            }
            Err(TryRecvError::Closed) => Err("命令通道已关闭，收藏操作未完成".to_owned()),
        };
        if self.owner() != Some(pending.owner) {
            return None;
        }
        match result.map_err(favorites::bridge_error) {
            Ok(value) => {
                self.error = None;
                self.form_error = None;
                if self.draft == pending.snapshot {
                    self.composing = false;
                    self.draft = FavoriteDraft::default();
                }
                self.pending_select = created_cid(&value);
                self.pending_notice = Some("已创建收藏".to_owned());
                Some(Query::Favorites(0))
            }
            Err(error) => {
                if self.composing && self.draft == pending.snapshot {
                    self.form_error = Some(error);
                } else {
                    self.form_error = None;
                    self.error = Some(format!("上一份收藏草稿提交失败：{error}"));
                }
                None
            }
        }
    }

    fn accept(&mut self, query: Query, value: Value) -> Result<Option<Query>, &'static str> {
        match query {
            Query::Favorites(offset) => {
                let page = serde_json::from_value::<FavoritePage>(value)
                    .map_err(|_| "收藏列表格式无效")?;
                if page.result.is_some_and(|code| code != 0 && code != SYNCING) {
                    return Err("Bridge 报告收藏列表读取失败");
                }
                self.apply_page(offset, page);
                // 新建成功后刷新到首页，新条目在列表里就自动选中并读详情。
                if offset == 0
                    && let Some(cid) = self.pending_select.take()
                {
                    if self.favorites.iter().any(|item| item.cid == cid) {
                        return Ok(Some(Query::Detail(cid)));
                    }
                    self.note = Some("已创建收藏；它不在第一页，可点“加载更多”查找".to_owned());
                }
                if self.catalog.scan_left > 0 {
                    self.catalog.scan_left -= 1;
                    if self.has_more && self.catalog.scan_left > 0 {
                        return Ok(Some(Query::Favorites(self.next_offset)));
                    }
                    if self.has_more {
                        self.note = Some("达到本次跨页上限，结果尚不完整，可继续加载".into());
                    }
                    self.stop_scan();
                }
            }
            Query::FavoriteGroups => self.catalog.accept_groups(value)?,
            Query::FavoriteWrite(_) => unreachable!("收藏写回执已在轮询中处理"),

            Query::Detail(cid) => {
                let detail =
                    serde_json::from_value::<Detail>(value).map_err(|_| "收藏详情格式无效")?;
                if detail.collection.cid != cid || !detail.collection.visible() {
                    return Err("该收藏已不可用，请刷新列表");
                }
                self.confirm_delete = false;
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
                self.flash_thumbnails = Thumbnails::default();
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
                self.flash_thumbnails = Thumbnails::default();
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
        use favorites::Coverage;
        if offset == 0 {
            self.favorites.clear();
            self.detail = None;
            self.selected = None;
            self.confirm_delete = false;
            self.seen_pages.clear();
            self.catalog.marked.clear();
            self.catalog.confirm_batch_delete = false;
            self.stop_scan();
            self.note = self.pending_notice.take();
        }
        let len = page.collection_list.len();
        let fingerprint: Vec<_> = page
            .collection_list
            .iter()
            .map(|item| PageRecord {
                cid: item.cid.clone(),
                status: item.status,
                modified: item.modify_time.as_ref().and_then(favorites::number),
                sequence: item.sequence.as_ref().and_then(favorites::number),
            })
            .collect();
        if len > 0 && !self.seen_pages.insert(fingerprint) {
            self.has_more = false;
            let reason = "Bridge 重复返回已读取的页面，覆盖不完整，请刷新重试";
            self.catalog.coverage = Coverage::Interrupted(reason);
            self.note = Some(reason.to_owned());
            return;
        }
        self.next_offset = offset.saturating_add(len);
        let more_expected = page.result == Some(SYNCING)
            || page
                .total_count
                .map_or(len >= PAGE_SIZE, |total| self.next_offset < total);
        self.has_more = len > 0 && more_expected;
        self.catalog.coverage = if self.has_more {
            Coverage::Partial
        } else if more_expected {
            Coverage::Interrupted("Bridge 提前返回空页，覆盖不完整，请刷新重试")
        } else {
            Coverage::Complete
        };
        for item in page.collection_list {
            if item.visible() {
                match self.favorites.iter_mut().find(|kept| kept.cid == item.cid) {
                    Some(kept) => *kept = item,
                    None => self.favorites.push(item),
                }
            } else if !item.cid.is_empty() {
                self.favorites.retain(|kept| kept.cid != item.cid);
                self.catalog.marked.remove(&item.cid);
                if self.selected.as_ref() == Some(&item.cid) {
                    self.selected = None;
                    self.detail = None;
                }
            }
        }
    }

    /// 断线立即清除快照、输入和在途回执；仅临时断线保留窗口的账号意图。
    pub fn reset(&mut self, account: usize, removed: bool) -> bool {
        let Some(Binding::Online(owner) | Binding::Waiting(owner)) = self.binding else {
            return false;
        };
        if owner.account != account {
            return false;
        }
        *self = Self {
            binding: (!removed).then_some(Binding::Waiting(owner)),
            ..Self::default()
        };
        true
    }
}

/// 新增回包的收藏编号：可能是字符串、数字，或包在 `collection` 里；取不到就只刷新列表不选中。
fn created_cid(value: &Value) -> Option<String> {
    let cid = value
        .get("cid")
        .or_else(|| value.pointer("/collection/cid"))?;
    match cid {
        Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_owned()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
