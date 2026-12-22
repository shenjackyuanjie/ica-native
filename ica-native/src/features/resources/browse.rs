//! QQ 收藏与闪传的浏览，以及收藏的新增与删除。
//!
//! 查询与写操作都只发给发起它的账号：换账号或关闭窗口时丢弃回执接收端，迟到的回包不会填进
//! 新账号的列表。收藏正文只按纯文本显示，不执行 HTML、不打开外链；闪传下载按用户选的目录落盘。

pub mod flash_thumbnail;

use self::flash_thumbnail::Thumbnails;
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
        favorite.insert("custom_group_id".into(), json!(0));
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

/// 在途的收藏写操作（新增或删除）。与读查询一样绑定发起时的账号：换号、断线即作废。
pub struct MutationPending {
    pub owner: Owner,
    pub kind: MutationKind,
    pub rx: oneshot::Receiver<Result<Value, String>>,
}

/// 写操作的类型；新增带着提交时的草稿快照，删除带着乐观摘除的快照。
#[derive(Clone, Debug)]
pub enum MutationKind {
    /// `snapshot` 是提交那一刻的草稿：成功回执只在草稿仍是它时才收起表单。
    Add { snapshot: FavoriteDraft },
    Delete {
        cid: String,
        /// 装箱：快照含整条收藏与详情两份 JSON，避免枚举每个值都占那么大。
        removed: Option<Box<RemovedFavorite>>,
    },
}

/// 删除时从列表与详情里摘下的内容，用于失败回滚。
#[derive(Clone, Debug)]
pub struct RemovedFavorite {
    /// 在原列表里的位置，回滚时按原位置放回。
    pub index: usize,
    pub item: Favorite,
    pub detail: Option<Detail>,
    /// 被删条目原本是否处于选中态；有值则回滚时一并恢复选中与详情。
    pub selected: Option<String>,
}

#[derive(Default)]
pub struct Browser {
    binding: Option<Binding>,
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
    pub flash_thumbnails: Thumbnails,
    /// 收藏检索与类型筛选，只作用于已加载条目。
    pub query: String,
    pub filter: FavoriteFilter,
    /// 已选好的闪传目标（账号 + 目录）；`urls` 回包到达后按它入队。
    pub target: Option<FlashTarget>,
    /// 一次 `urls` 回包带来的待入队文件。
    pub downloads: Vec<FlashDownload>,
    /// 在途的收藏写操作；同一时刻只允许一个。
    pub mutation: Option<MutationPending>,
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
        let snapshot = self.draft.clone();
        self.mutation = Some(MutationPending {
            owner,
            kind: MutationKind::Add { snapshot },
            rx,
        });
        Ok(())
    }

    /// 发起删除：先乐观摘下列表、详情与选中态；失败时按快照回滚。
    pub fn begin_delete(
        &mut self,
        owner: Owner,
        cid: &str,
        rx: oneshot::Receiver<Result<Value, String>>,
    ) -> Result<(), &'static str> {
        if self.pending.is_some() || self.mutation.is_some() {
            return Err("正在处理上一个请求，请稍候");
        }
        let Some(index) = self.favorites.iter().position(|item| item.cid == cid) else {
            return Err("该收藏已不在列表中，请刷新后重试");
        };
        let item = self.favorites.remove(index);
        let was_selected = self.selected.as_deref() == Some(cid);
        let removed = RemovedFavorite {
            index,
            item,
            detail: if was_selected {
                self.detail.take()
            } else {
                None
            },
            selected: if was_selected {
                self.selected.take()
            } else {
                None
            },
        };
        self.confirm_delete = false;
        self.error = None;
        self.mutation = Some(MutationPending {
            owner,
            kind: MutationKind::Delete {
                cid: cid.to_owned(),
                removed: Some(Box::new(removed)),
            },
            rx,
        });
        Ok(())
    }

    /// 写操作没能提交（离线、命令通道关闭等）：删除回滚、保留草稿，并给出原因。
    pub fn reject_mutation(&mut self, error: &str) {
        let Some(pending) = self.mutation.take() else {
            return;
        };
        match pending.kind {
            MutationKind::Add { .. } => self.form_error = Some(error.to_owned()),
            MutationKind::Delete { removed, .. } => {
                if let Some(removed) = removed {
                    self.restore(*removed);
                }
                self.error = Some(error.to_owned());
            }
        }
    }

    /// 打开新建表单：从空草稿开始。
    pub fn open_composer(&mut self) {
        self.composing = true;
        self.form_error = None;
        self.draft = FavoriteDraft::default();
    }

    /// 放弃草稿并收起表单；不改在途写操作，其回执会因草稿快照不一致而不动新内容。
    pub fn discard_draft(&mut self) {
        self.composing = false;
        self.form_error = None;
        self.draft = FavoriteDraft::default();
    }

    /// 把乐观摘除的条目按原位置放回，并恢复它原本的选中与详情。
    fn restore(&mut self, removed: RemovedFavorite) {
        let index = removed.index.min(self.favorites.len());
        self.favorites.insert(index, removed.item);
        if let Some(selected) = removed.selected {
            self.selected = Some(selected);
            self.detail = removed.detail;
        }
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
        self.note = None;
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

    /// 处理在途写操作的回执：成功就发首页刷新查询，失败则回滚删除或保留草稿并说明原因。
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
        // 登录代际已变：旧账号的写回执不能落到新账号的列表上。
        if self.owner() != Some(pending.owner) {
            self.error = Some("账号已变更，收藏操作结果已丢弃，请重新读取列表".to_owned());
            return None;
        }
        match pending.kind {
            MutationKind::Add { snapshot } => match result {
                Ok(value) => {
                    self.error = None;
                    self.form_error = None;
                    // 回执只作用于提交时的草稿：期间用户改过文字或取消后重写了新草稿，就保留他们的内容。
                    if self.draft == snapshot {
                        self.composing = false;
                        self.draft = FavoriteDraft::default();
                    }
                    self.pending_select = created_cid(&value);
                    self.pending_notice = Some("已创建收藏".to_owned());
                    Some(Query::Favorites(0))
                }
                Err(error) => {
                    if self.composing && self.draft == snapshot {
                        // 草稿仍是提交出去的那份：就在表单里显示原因，方便直接改完重试。
                        self.form_error = Some(error);
                    } else {
                        // 表单已收起或草稿已改：原因不能藏在看不到的表单里，改在列表上方提示。
                        self.form_error = None;
                        self.error = Some(format!("上一份收藏草稿提交失败：{error}"));
                    }
                    None
                }
            },
            MutationKind::Delete { cid, removed } => {
                let receipt = match result {
                    Ok(value) => delete_receipt(&value, &cid),
                    Err(error) => {
                        DeleteReceipt::Refused(format!("{error}，已恢复列表，可刷新核对"))
                    }
                };
                match receipt {
                    DeleteReceipt::Confirmed => {
                        self.error = None;
                        self.note = None;
                        self.pending_notice = Some("已删除收藏".to_owned());
                        Some(Query::Favorites(0))
                    }
                    DeleteReceipt::Refused(error) => {
                        if let Some(removed) = removed {
                            self.restore(*removed);
                        }
                        self.error = Some(error);
                        None
                    }
                    DeleteReceipt::Unconfirmed => {
                        // 回执没给出可核对的结果：先恢复列表不误删，再刷新首页以服务端为准。
                        if let Some(removed) = removed {
                            self.restore(*removed);
                        }
                        self.error = None;
                        self.pending_notice =
                            Some("Bridge 未给出明确的删除结果，已恢复列表并刷新核对".to_owned());
                        Some(Query::Favorites(0))
                    }
                }
            }
        }
    }

    fn accept(&mut self, query: Query, value: Value) -> Result<Option<Query>, &'static str> {
        match query {
            Query::Favorites(offset) => {
                let page = serde_json::from_value::<FavoritePage>(value)
                    .map_err(|_| "收藏列表格式无效")?;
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
            }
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
        if offset == 0 {
            self.favorites.clear();
            self.detail = None;
            self.selected = None;
            self.confirm_delete = false;
            self.last_page_ids.clear();
            // 写操作后的首页刷新带着结果提示回来；普通刷新时这里是空的，仍会清掉旧提示。
            self.note = self.pending_notice.take();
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

/// 删除回执的三种结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteReceipt {
    /// `results` 里该 cid 的 `result == 0`，服务端明确删除成功。
    Confirmed,
    /// 服务端或通道明确报告失败，附带可读原因。
    Refused(String),
    /// 网关说 ok 但给不出可核对的结果（缺 data、缺 results 或没有该 cid）：不能当成已删除。
    Unconfirmed,
}

/// 解析删除回执：只有逐条结果里该 cid 的 `result == 0` 才算确认；
/// 缺 `data`/`results` 或找不到该 cid 一律视为未确认，由调用方恢复列表并刷新核对。
pub fn delete_receipt(value: &Value, cid: &str) -> DeleteReceipt {
    let Some(results) = value.get("results").and_then(Value::as_array) else {
        return DeleteReceipt::Unconfirmed;
    };
    let Some(entry) = results
        .iter()
        .find(|entry| entry.get("id").is_some_and(|id| id_matches(id, cid)))
    else {
        return DeleteReceipt::Unconfirmed;
    };
    match entry.get("result").and_then(Value::as_i64) {
        Some(0) => DeleteReceipt::Confirmed,
        Some(code) => {
            DeleteReceipt::Refused(format!("收藏删除未成功（结果码 {code}），已恢复列表"))
        }
        None => DeleteReceipt::Unconfirmed,
    }
}

fn id_matches(id: &Value, cid: &str) -> bool {
    match id {
        Value::String(text) => text == cid,
        Value::Number(number) => number.to_string() == cid,
        _ => false,
    }
}
