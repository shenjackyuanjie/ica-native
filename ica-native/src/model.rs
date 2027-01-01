//! 两种数据来源共享的会话状态；演示数据从不写进连接模式。

use crate::ica::{IcaCommand, types::message::Mention};
use crate::{
    app::demo, bridge::Bridge, chat::composer, chat::history::History, chat::shell::Shell,
};
use chrono::Local;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct PendingFile {
    /// 文件名，来自安全路径的最后一段。
    pub name: String,
    /// 发送时重新打开并校验的本地路径。
    pub path: PathBuf,
    /// 选择时记录的文件大小，发送前必须保持一致。
    pub size: u64,
    /// 发送给 Bridge 的 MIME 类型。
    pub file_type: String,
}

/// 本人发言与群聊会话的默认标识色。
pub const ACCENT_SELF: u32 = 0x0047_60D9;
/// 他人发言与好友会话的默认标识色。
pub const ACCENT_OTHER: u32 = 0x0036_8677;

/// 单条消息最多携带的图片数。
pub const MAX_IMAGES: usize = 9;
/// 单条图文消息的发送预算（单张与合计共用）。Base64 后约 85.3 MiB，给 Bridge
/// 的 100 MiB JSON 上限留出正文、引用及协议字段的余量。
pub const MAX_SEND_IMAGE_BYTES: usize = 64 << 20;
/// 一条聊天消息内嵌原图的文件预算，单张和合计共用。
pub const MAX_INLINE_IMAGE_BYTES: usize = 64 << 20;
/// 普通图片缓存、下载和贴图库的单图预算。
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// 相册、收藏和合并转发的原有总预算。
pub const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;
/// 引用附件无法继续显示时使用的占位正文。
pub const QUOTE_ATTACHMENT_PLACEHOLDER: &str = "[图片或附件]";

/// 内嵌或本地图片共享编码数据。远程图仅在原图加载完成后填充 bytes，预览另存。
#[derive(Clone, Default)]
pub struct Picture {
    pub sticker: bool,
    pub bytes: Option<Arc<[u8]>>,
    /// 显示用预览，可按显示规格拖出，不作为保存原图、转发或收藏的原始数据。
    pub preview: Option<Arc<[u8]>>,
    pub gif: bool,
    pub remote: Option<crate::media::Remote>,
    /// 被自动来源白名单拒绝、但可由用户右键手动加载的第三方外链。
    pub external: Option<String>,
    pub loading: bool,
    /// 远程图片当前所处阶段，用于向用户区分网络请求与本地解码。
    pub load_stage: PictureLoadStage,
    pub error: Option<&'static str>,
    /// 原图实测文件字节数优先；未取得原图时沿用附件声明或原图响应头。
    pub original_size: Option<u64>,
    /// 上次加载遇到的下载、解码或本地归档限制。
    pub image_limit: Option<crate::media::ChatImageLimit>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PictureLoadStage {
    #[default]
    Idle,
    Downloading,
    Decoding,
}

impl Picture {
    /// 返回可用于绘制的原图或预览字节，原图优先。
    pub fn display_bytes(&self) -> Option<&Arc<[u8]>> {
        self.bytes.as_ref().or(self.preview.as_ref())
    }

    /// 从本地编码字节构造图片，并按内容推断是否为表情。
    pub fn local(bytes: impl Into<Arc<[u8]>>) -> Self {
        let bytes = bytes.into();
        Self {
            sticker: crate::media::visual::local_sticker(&bytes),
            bytes: Some(bytes),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reaction {
    pub id: String,
    pub kind: u8,
    pub count: usize,
    pub clicked: bool,
}

/// 协议事实：撤回和隐藏可以同时成立，显示操作只修改 reveal，闪照永远不可见。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Visibility {
    pub deleted: bool,
    pub hide: bool,
    pub flash: bool,
    pub reveal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redaction {
    Flash,
    Hidden,
    Recalled,
    Removed,
}

impl Redaction {
    /// 返回遮蔽状态在界面上使用的稳定中文标签。
    pub fn label(self) -> &'static str {
        match self {
            Self::Flash => "闪照不支持查看",
            Self::Hidden => "消息已隐藏",
            Self::Recalled => "消息已撤回",
            Self::Removed => "消息已删除",
        }
    }
}

impl Visibility {
    /// 新隐藏/撤回会撤销旧显示决定；重复历史行只在明确给出 reveal 时改变决定。
    /// 合并来自 Bridge 的显隐事实；`reveal` 只接受显式恢复操作。
    pub fn merge(&mut self, incoming: Self, reveal: Option<bool>) {
        let masked = (incoming.hide && !self.hide) || (incoming.deleted && !self.deleted);
        self.hide |= incoming.hide;
        self.deleted |= incoming.deleted;
        self.flash |= incoming.flash;
        self.reveal = reveal.unwrap_or(self.reveal && !masked);
    }
    /// 从协议消息复制显隐字段，不读取正文或附件。
    pub fn from_wire(m: &crate::ica::types::message::Message) -> Self {
        Self {
            deleted: m.deleted,
            hide: m.hide,
            flash: m.flash,
            reveal: m.reveal,
        }
    }

    /// 返回当前应显示的遮蔽原因；显式恢复后的消息返回 `None`。
    pub fn redaction(self) -> Option<Redaction> {
        if self.flash {
            Some(Redaction::Flash)
        } else if self.reveal {
            None
        } else if self.hide {
            Some(Redaction::Hidden)
        } else if self.deleted {
            Some(Redaction::Recalled)
        } else {
            None
        }
    }
}

#[derive(Clone, Default)]
pub struct Message {
    pub id: u64,
    /// 只跟踪可转发内容的变更；下载原图、反应或布局变化不影响待办。
    pub content_version: u64,
    pub remote_id: String,
    pub timestamp_ms: i64,
    pub sender_id: i64,
    pub role: String,
    pub title: String,
    pub mentions: Vec<Mention>,
    pub forward: Option<crate::chat::forward::Card>,
    pub visibility: Visibility,
    pub protocol_system: bool,
    /// 派生的隐藏占位与交互门禁，协议状态只读 visibility。
    pub hidden: bool,
    pub recall_info: Option<crate::ica::types::message::RecallInfo>,
    pub original_text: Option<String>,
    pub downloads: Vec<crate::ica::types::files::MessageFile>,
    pub raw_msg: Option<serde_json::Value>,
    /// 收到的原始协议消息对象，供 renewMessage / getMsgNewURL 等需要完整协议消息的操作复用。
    pub wire: Option<Arc<serde_json::Value>>,
    pub code: Option<serde_json::Value>,
    pub markdown: bool,
    pub button_rows: Vec<Vec<(String, String)>>,
    pub reactions: Vec<Reaction>,
    pub author: String,
    /// 自己的气泡显示“我”；协议引用仍使用原始发言人名。
    pub reply_author: Option<String>,
    pub avatar: String,
    pub color: u32,
    pub time: String,
    pub text: String,
    pub mine: bool,
    /// 仅表情面板显式插入的超级表情为真：正文是真实 QLottie 标记，Bridge 应还原成表情元素；
    /// 手打的同形文本为假，按普通文字原样发送。
    pub super_face: bool,
    pub images: Vec<Picture>,
    /// 只保留协议引用所需的文件描述，不回传原始图片地址或内嵌数据。
    pub reply_files: Vec<crate::ica::types::files::MessageFile>,
    pub file: Option<String>,
    pub pending_file: Option<PendingFile>,
    pub quote: Option<String>,
    /// 被引用消息的原始发言人；渲染时与 `quote` 正文分开显示，`quote` 仍保留协议草稿使用的合并文本。
    pub quote_author: Option<String>,
    pub quote_id: Option<String>,
    /// 系统提示或遮蔽占位，均禁止普通消息交互。
    pub system: bool,
}

impl Message {
    /// 判断消息当前是否显示为撤回占位。
    pub fn recalled(&self) -> bool {
        self.visibility.redaction() == Some(Redaction::Recalled)
    }

    /// 判断消息是否仍保留可以恢复、复制或渲染的内容。
    pub fn has_payload(&self) -> bool {
        self.original_text.is_some()
            || (self.visibility.redaction().is_none() && !self.text.is_empty())
            || !self.images.is_empty()
            || !self.downloads.is_empty()
            || self.forward.is_some()
            || self.file.is_some()
            || self.code.is_some()
            || self.raw_msg.is_some()
            || self.quote.is_some()
    }

    /// 判断撤回消息是否具备“显示已撤回内容”的条件。
    pub fn can_reveal_recall(&self) -> bool {
        self.recalled() && self.has_payload()
    }

    /// 恢复撤回消息的显示投影；失败时不改变原消息。
    pub fn show_recalled(&mut self) -> bool {
        if !self.can_reveal_recall() {
            return false;
        }
        self.set_visibility(Visibility {
            reveal: true,
            ..self.visibility
        });
        true
    }

    /// 标记消息撤回并保留可恢复的原始正文。
    pub fn mark_recalled(&mut self, recall: Option<crate::ica::types::message::RecallInfo>) {
        if recall.is_some() {
            self.recall_info = recall;
        }
        self.set_visibility(Visibility {
            deleted: true,
            reveal: false,
            ..self.visibility
        });
    }

    /// 按当前显隐状态写入正文，遮蔽消息会把内容保存到恢复槽位。
    pub fn set_content(&mut self, text: String) {
        if self.visibility.redaction().is_some() {
            self.original_text = (!text.is_empty()).then_some(text);
        } else {
            self.text = text;
        }
    }

    /// text 是旧视图、复制和摘要使用的安全投影；原文只在遮蔽期间另存，不根据文案判断状态。
    /// 应用显隐投影，同时更新隐藏/系统派生字段和图片加载门禁。
    pub fn set_visibility(&mut self, flags: Visibility) {
        let previous = self.visibility.redaction();
        let next = flags.redaction();
        if let Some(reason) = next {
            if previous.is_none() && !self.text.is_empty() {
                self.original_text = Some(std::mem::take(&mut self.text));
            }
            self.text = reason.label().into();
        } else if previous.is_some() {
            self.text = self.original_text.take().unwrap_or_default();
        }
        if next.is_some() {
            for picture in &mut self.images {
                picture.loading = false;
            }
        }
        self.visibility = flags;
        self.hidden = next == Some(Redaction::Hidden);
        self.system = self.protocol_system || next.is_some();
    }

    /// 编辑器只需引用身份和摘要，不能让草稿长期持有下载缓存。
    pub fn as_reference(&self) -> Self {
        Self {
            id: self.id,
            remote_id: self.remote_id.clone(),
            sender_id: self.sender_id,
            author: self.author.clone(),
            text: self.text.clone(),
            images: vec![Picture::default(); self.images.len()],
            file: self.file.clone(),
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub struct Room {
    /// 界面键在所有账号间唯一，不直接拿协议房间号做缓存键。
    pub id: i64,
    /// 原协议房间号仅与 account 组合使用；不能代替窗口和列表绑定的 id。
    pub remote_id: i64,
    /// 所属 Bridge 账号序号。
    pub account: usize,
    /// 会话显示名。
    pub name: String,
    /// 会话副标题，例如成员数或好友备注。
    pub subtitle: String,
    /// 列表下发的 lastMessage 摘要。协议里没有消息 ID，只能给还没加载历史的会话做预览，
    /// 绝不写进 messages，也不据此替用户发起补历史请求。
    pub snapshot: Option<Box<Message>>,
    /// 摘要被撤回或隐藏作废时的活跃时间；不晚于它的列表快照不允许再填回摘要。
    pub snapshot_floor_ms: i64,
    pub avatar: String,
    /// 会话列表和气泡使用的默认颜色。
    pub color: u32,
    /// 当前本地未读数。
    pub unread: usize,
    /// 是否置顶会话。
    pub pinned: bool,
    /// 是否静音会话。
    pub muted: bool,
    /// 是否被本地忽略。
    pub hidden: bool,
    pub manual_unread: bool,
    pub unread_request: Option<u64>,
    /// 设置广播 updateRoom(room,false) 不触发贴底自动已读。
    pub suppress_auto_read: bool,
    pub mirror: crate::app::storage::RoomMirror,
    pub activity_ms: i64,
    pub counted_through_ms: i64,
    pub read_through_ms: i64,
    pub priority: u8,
    pub notify_mode: u8,
    pub auto_download: Option<bool>,
    pub download_path: Option<String>,
    pub at_me: bool,
    pub at_all: bool,
    /// 最近一条触发 @我的本地消息键；点击会话列表中的 @我 会跳到这里。
    pub mention_target: Option<u64>,
    pub group: bool,
    pub messages: Vec<Message>,
    pub draft: composer::Draft,
    pub reply: Option<Message>,
    pub has_older: bool,
    pub loading: bool,
    pub lookup: crate::chat::lookup::Lookup,
    pub selection: crate::chat::message_ops::Selection,
}

impl Room {
    /// 会话列表要展示的最新一条：已校验消息优先，列表摘要只在它更新时补位。
    ///
    /// 历史分页、首屏 ACK 和实时推送可能交错到达，`messages.last()` 不一定是时间上
    /// 最新的一条。按时间和稳定行 ID 取最大值，避免左侧会话列表在旧页回填时来回切换
    /// 发言人；同一时间戳下优先使用已校验的消息（它的本地 ID 大于摘要的默认零值）。
    pub fn latest(&self) -> Option<&Message> {
        self.snapshot
            .as_deref()
            .into_iter()
            .chain(self.messages.iter())
            .max_by_key(|message| (message.timestamp_ms, message.id))
    }
}

/// 会话数据来源：演示只存在于内存；只读历史来自本地 SQLite；实时来自 Bridge。
/// 只读模式没有桥接，但不是演示：禁止演示假数据、假动作与任何写操作。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Demo,
    ReadOnly,
    Live,
}

pub struct Chat {
    pub rooms: Vec<Room>,
    /// 当前账号的列表锚点，即使主窗口已退出会话也保留。
    pub selected: usize,
    pub main_room_closed: bool,
    pub status: String,
    pub send_key: composer::SendKey,
    pub focus_composer: bool,
    pub auto_push: bool,
    pub history: History,
    pub thumbnails: crate::media::Thumbnails,
    pub shell: Shell,
    pub viewer: crate::media::viewer::Viewer,
    pub windows: crate::app::windows::Windows,
    pub preferences: crate::preferences::Preferences,
    pub favorites: composer::Favorites,
    pub drafts: crate::chat::composer::drafts::Drafts,
    pub directory: crate::directory::Directory,
    pub forward: crate::chat::forward::Forward,
    pub gallery: crate::media::gallery::Gallery,
    pub resources: crate::features::resources::Resources,
    pub transfers: crate::media::transfers::Transfers,
    pub original_save: crate::media::original_save::Save,
    pub voice: crate::media::voice::Voice,
    pub desktop: crate::app::desktop::Desktop,
    pub auto_sign: crate::features::auto_sign::AutoSign,
    pub relation: crate::features::relation::Relation,
    pub groups: crate::chat::groups::Groups,
    pub group_editor: crate::chat::group_editor::GroupEditor,
    /// 本地历史库：只读离线历史（A07）或 Bridge 事件镜像（G14），默认未启用。
    pub storage: crate::app::storage::Storage,
    pub bridge: Option<Bridge>,
    /// 普通聊天附件的暂态上传反馈。
    pub file_uploads: crate::chat::upload::Uploads,
}

impl Default for Chat {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Chat {
    /// 统一门禁：所有按数据来源分流的判断都从这里取，不再各自看 `bridge.is_none()`。
    pub fn mode(&self) -> Mode {
        if self.bridge.is_some() {
            Mode::Live
        } else if self.storage.local.is_some() {
            Mode::ReadOnly
        } else {
            Mode::Demo
        }
    }

    /// 判断当前是否是内存演示模式。
    pub fn is_demo(&self) -> bool {
        self.mode() == Mode::Demo
    }

    /// 判断当前是否是只读本地历史模式。
    pub fn is_read_only(&self) -> bool {
        self.mode() == Mode::ReadOnly
    }

    /// 判断当前是否连接了 Bridge。
    pub fn is_live(&self) -> bool {
        self.mode() == Mode::Live
    }

    /// 创建在线、只读或离线演示会话的统一初始状态。
    pub fn new(bridge: Option<Bridge>) -> Self {
        let mut chat = Self::connecting();
        if let Some(connection) = bridge {
            chat.rooms.push(Room::default());
            chat.bridge = Some(connection);
        } else {
            chat.rooms = demo::rooms();
            chat.groups = crate::chat::groups::Groups::demo(&chat.rooms);
            chat.status = "离线演示".into();
        }
        chat
    }

    /// 创建等待连接的空状态，不读取配置也不生成演示数据。
    pub fn connecting() -> Self {
        Self {
            rooms: Vec::new(),
            selected: 0,
            main_room_closed: false,
            status: "正在连接…".into(),
            send_key: Default::default(),
            focus_composer: false,
            auto_push: false,
            history: Default::default(),
            thumbnails: Default::default(),
            shell: Default::default(),
            viewer: Default::default(),
            windows: Default::default(),
            preferences: Default::default(),
            favorites: Default::default(),
            drafts: Default::default(),
            directory: Default::default(),
            forward: Default::default(),
            gallery: Default::default(),
            resources: Default::default(),
            transfers: Default::default(),
            original_save: Default::default(),
            voice: Default::default(),
            desktop: Default::default(),
            auto_sign: Default::default(),
            relation: Default::default(),
            groups: Default::default(),
            group_editor: Default::default(),
            storage: Default::default(),
            bridge: None,
            file_uploads: Default::default(),
        }
    }

    /// 协议层先完成身份、房间和消息更新，再交给各功能消费，避免回调借用桥接通道。
    /// 消费 Bridge 事件队列，并按领域顺序更新会话、消息、媒体和本地镜像。
    pub fn route_updates(&mut self) {
        use crate::bridge::Update;
        let (updates, raw_events) = {
            let Some(bridge) = &mut self.bridge else {
                return;
            };
            (
                std::mem::take(&mut bridge.updates),
                bridge.drain_raw_events(),
            )
        };
        for update in updates {
            match update {
                Update::Event(account, event) => {
                    self.file_uploads.event(account, &event);
                    crate::directory::event(self, account, &event);
                    crate::chat::shell::event(self, account, &event);
                    crate::chat::forward::event(self, account, &event);
                }
                Update::Reset(account, removed) => {
                    self.file_uploads.reset(account);
                    crate::features::auto_sign::reset(self, account);
                    crate::features::relation::reset(self, account);
                    self.shell.reset_account(account);
                    self.directory.reset(account);
                    self.forward.disconnect(account);
                    self.gallery.reset(account, removed);
                    self.resources.reset(account, removed);
                    self.transfers.reset(account, removed);
                    self.voice.reset(account, removed);
                    self.desktop.reset(account, removed);
                    self.favorites.stickers.roaming.reset(account);
                    crate::chat::lookup::on_reset(self, account, removed);
                    crate::chat::message_ops::on_reset(self, account, removed);
                    if removed {
                        self.favorites.remove_account(account);
                    }
                }
                Update::Incoming(_, id) => {
                    if let Some(index) = self.rooms.iter().position(|r| r.id == id) {
                        crate::preferences::incoming(self, index);
                    }
                }
            }
        }
        crate::chat::composer::stickers::tick(self);
        for (account, uin, delivery) in raw_events {
            let event = match delivery {
                crate::bridge::Delivery::Event(event) => event,
                crate::bridge::Delivery::Renewal(renewal) => {
                    let renewal = renewal.as_ref();
                    crate::chat::lookup::on_renewal(self, renewal);
                    crate::media::transfers::on_renewal(self, renewal);
                    self.gallery.renew(renewal);
                    crate::app::storage::on_renewal(self, renewal);

                    continue;
                }
            };
            crate::chat::message_ops::on_event(self, uin, &event);
            crate::chat::lookup::on_event(self, uin, &event);
            crate::media::gallery::on_event(self, uin, &event);
            crate::features::resources::on_event(self, uin, &event);
            crate::media::transfers::on_event(self, uin, &event);
            crate::media::voice::on_event(self, uin, &event);
            crate::app::desktop::on_event(self, uin, &event);
            crate::chat::composer::stickers::on_event(self, account, uin, &event);
            // 本地历史库镜像（G14）：只写已确认账号自己的库，失败写状态栏。
            crate::app::storage::on_event(self, uin, &event);
        }
        // 只有发生显隐变化的键才需要跨视图失效；以当前最终投影为准。
        let visibility = self.bridge.as_mut().map_or_default(|b| b.take_visibility());
        for (account, room, id, blocked) in visibility {
            if blocked {
                crate::chat::lookup::on_removed(self, account, room, std::slice::from_ref(&id));
                self.gallery.discard(account, room, &id);
                if self.transfers.video.as_ref().is_some_and(|video| {
                    video.account == account
                        && room.is_none_or(|r| r == video.remote_room)
                        && video.remote_msg_id == id
                }) {
                    self.transfers.video = None;
                }
            } else {
                crate::chat::lookup::on_revealed(self, account, room, &id);
            }
        }
        // 合并同批事件和 UI 变更，只落盘有改动的房间及权威分组。
        crate::app::storage::sync(self);
    }

    /// 返回当前选中会话；调用方应先确保 `selected` 仍在 `rooms` 范围内。
    pub fn room(&self) -> &Room {
        &self.rooms[self.selected]
    }

    /// 返回当前选中会话的可变引用。
    pub fn room_mut(&mut self) -> &mut Room {
        &mut self.rooms[self.selected]
    }

    /// 返回主窗当前会话下标；主窗已关闭或列表为空时返回 `None`。
    pub fn main_room_index(&self) -> Option<usize> {
        (!self.main_room_closed && self.selected < self.rooms.len()).then_some(self.selected)
    }

    /// 关闭主窗会话并先保存当前房间草稿。
    pub fn close_main_room(&mut self) {
        self.end_startup_selection();
        crate::chat::composer::drafts::flush_room(self, self.selected);
        self.main_room_closed = true;
        self.focus_composer = false;
    }

    /// 选择会话并按当前偏好恢复草稿、历史和已读水位。
    pub fn select(&mut self, index: usize) {
        if index >= self.rooms.len() {
            return;
        }
        self.end_startup_selection();
        let changed = self.selected != index;
        let entering = changed || self.main_room_closed;
        self.main_room_closed = false;
        if changed {
            // 切走前落盘；平移模式把草稿带到新会话，关闭时切到新会话再读回自己的草稿。
            let previous = self.selected;
            crate::chat::composer::drafts::switch(self, previous, index);
        }
        self.selected = index;
        if entering {
            crate::media::reopen(&mut self.rooms[index]);
            if self.is_demo() {
                demo::images::reopen(&mut self.rooms[index]);
            }
            crate::chat::composer::drafts::open(self, index);
            // 只在进入会话时记录未读边界；不读取或修改未读计数。
            // 先记录再清手动未读，避免把“标为未读”误当成真实未读边界。
            self.history.begin_room(&self.rooms[index]);
            crate::chat::lookup::request_unread_target(self, index);
        }
        self.rooms[index].manual_unread = false;
        self.rooms[index].suppress_auto_read = false;
        self.focus_composer = true;
        // 离线只读库的首屏不受网络偏好约束；联网首屏是否向 Bridge 自动拉取由 fetch 内部按偏好判断。
        self.fetch(index, false);
        // 选中即已读：边界已在上面记录，这里只把本地与远端未读推进到当前消息。
        if self.preferences.committed_reading().select_marks_read {
            let _ = crate::chat::shell::mark_read(self, index);
        }
    }

    /// 用户主动操作会话列表后，不再让启动首选账号在后台覆盖当前选择。
    /// 停止启动时的自动选中逻辑，表示用户已经主动操作会话列表。
    pub fn end_startup_selection(&mut self) {
        if let Some(bridge) = &mut self.bridge {
            bridge.end_startup_selection();
        }
    }

    /// 按会话所属账号派发命令，拒绝离线模式、失效会话和跨账号借用。
    pub fn dispatch(
        &self,
        index: usize,
        make: impl FnOnce(i64) -> IcaCommand,
    ) -> Result<(), &'static str> {
        let room = self.rooms.get(index).ok_or("会话已失效")?;
        let bridge = self.bridge.as_ref().ok_or("离线演示不连接 Bridge")?;
        if !bridge.can_dispatch(room) {
            return Err("账号或会话不可用");
        }
        bridge.dispatch_account(room.account, make(room.remote_id))
    }

    /// 按账号派发不绑定具体房间的命令。
    pub fn dispatch_account(
        &self,
        account: usize,
        command: IcaCommand,
    ) -> Result<(), &'static str> {
        self.bridge
            .as_ref()
            .ok_or("离线演示不连接 Bridge")?
            .dispatch_account(account, command)
    }

    /// 只允许目标房间所属连接派发，失联或身份未确认时不借用其他账号。
    /// 只允许目标房间所属连接派发命令，返回是否已接受。
    pub fn submit_to_room(&self, index: usize, command: IcaCommand) -> bool {
        self.dispatch(index, |_| command).is_ok()
    }

    /// 查询账号/会话头像；关闭头像偏好时直接返回 `None`。
    pub fn avatar(&self, account: usize, remote: i64, group: bool) -> Option<cpui::Bitmap> {
        if self.preferences.hide_avatars {
            return None;
        }
        crate::media::avatars::lookup(self.bridge.as_ref(), account, remote, group)
    }

    /// 返回账号已确认的 QQ 号；演示模式使用合成身份，未确认时返回 `None`。
    pub fn account_uid(&self, account: usize) -> Option<i64> {
        match &self.bridge {
            Some(bridge) => bridge.account_uid(account),
            None => match &self.storage.local {
                // 只读历史库记住自己属于哪个账号，离线界面不再冒充演示账号。
                Some(history) => (account == 0).then_some(history.uin),
                None => (account == 0 && !self.rooms.is_empty()).then_some(10001),
            },
        }
    }

    /// 返回当前模型中出现过的账号序号，去重并排序。
    pub fn accounts(&self) -> Vec<usize> {
        if let Some(bridge) = &self.bridge {
            return bridge.accounts();
        }
        let mut accounts: Vec<_> = self.rooms.iter().map(|r| r.account).collect();
        accounts.sort_unstable();
        accounts.dedup();
        accounts
    }

    /// 打开或恢复一个会话，并把它设为当前会话。
    pub fn open_room(
        &mut self,
        account: usize,
        remote_id: i64,
        name: String,
    ) -> Result<usize, &'static str> {
        if remote_id == 0 {
            return Err("会话编号无效");
        }
        let index = if let Some(i) = self
            .rooms
            .iter()
            .position(|r| r.account == account && r.remote_id == remote_id)
        {
            i
        } else {
            let mut mirror = Default::default();
            let id = if let Some(bridge) = &mut self.bridge {
                bridge.local_room_id(account, remote_id, self.rooms.len(), &mut mirror)?
            } else {
                if !self.rooms.iter().any(|r| r.account == account) {
                    return Err("账号不可用");
                }
                self.rooms.iter().map(|r| r.id).max().unwrap_or(0) + 1
            };
            let avatar = name.chars().take(1).collect();
            self.rooms.push(Room {
                mirror,
                id,
                account,
                remote_id,
                name,
                avatar,
                group: remote_id < 0,
                color: ACCENT_SELF,
                priority: 3,
                has_older: self.bridge.is_some(),
                ..Default::default()
            });
            self.rooms.len() - 1
        };
        self.rooms[index].hidden = false;
        self.select(index);
        Ok(index)
    }

    /// 按当前模式获取首屏或更早一页历史。
    pub fn fetch(&mut self, index: usize, older: bool) {
        if !self.is_live() {
            // 无桥接时只有只读历史库会真的取页；离线演示在这里是空操作。
            if self.is_read_only() {
                crate::app::storage::fetch_local(self, index, older);
            }
            return;
        }
        // 「切换会话时自动获取历史」只约束自动向 Bridge 取最近首屏；用户上翻旧页与本地读取不受影响。
        if !older && !self.preferences.committed_reading().fetch_history_on_open {
            return;
        }
        if let Some(bridge) = &mut self.bridge
            && let Err(error) = bridge.fetch(&mut self.rooms[index], older)
        {
            self.status = error.into();
        }
    }

    /// 重试当前会话最近一页历史请求。
    pub fn retry_latest_history(&mut self, index: usize) {
        if let (Some(bridge), Some(room)) = (&mut self.bridge, self.rooms.get_mut(index))
            && let Err(error) = bridge.retry_latest_history(room)
        {
            self.status = error.into();
        }
    }

    #[cfg(test)]
    pub fn load_older(&mut self) {
        self.load_older_at(self.selected);
    }

    /// 读取指定会话的更早消息；失效下标或无更多记录时静默返回。
    pub fn load_older_at(&mut self, index: usize) {
        let live = self.is_live();
        let read_only = self.is_read_only();
        let Some(room) = self.rooms.get_mut(index) else {
            return;
        };
        if room.loading || !room.has_older {
            return;
        }
        if live {
            self.fetch(index, true);
        } else if read_only {
            // 只读历史库：上面已检查过 loading 与 has_older，交给分页器按游标往前读。
            crate::app::storage::fetch_local(self, index, true);
        } else {
            demo::load_older(room);
        }
    }

    /// 请求一张聊天图片，按偏好选择预览或原图质量。
    pub fn load_picture(&mut self, room_index: usize, message_id: u64, index: usize) {
        let reading = self.preferences.committed_reading();
        let request = crate::media::Request {
            message: message_id,
            index,
            quality: if reading.original_images {
                crate::media::Quality::Original
            } else {
                crate::media::Quality::Preview
            },
        };
        if self.is_demo() {
            self.load_demo_picture(room_index, request);
            return;
        }
        if let Some(bridge) = &mut self.bridge
            && let Some(room) = self.rooms.get_mut(room_index)
            && let Err(error) = bridge.load_picture_with_limit(room, request, Some(reading), true)
        {
            self.status = error.into();
        }
    }

    /// 加载离线演示图片；成功或命中缓存时返回 `true`。
    pub fn load_demo_picture(&mut self, index: usize, request: crate::media::Request) -> bool {
        if !self.is_demo() {
            return false;
        }
        let Some(room) = self.rooms.get_mut(index) else {
            return false;
        };
        let limit = self
            .preferences
            .committed_reading()
            .chat_image_limit_bytes();
        match demo::images::load(room, request, limit) {
            Some(demo::images::Loaded::CacheHit) => self.status = "离线样片：磁盘缓存命中".into(),
            Some(demo::images::Loaded::CacheMiss) => {
                self.status = "离线样片：从内置素材加载（未命中磁盘缓存）".into();
            }
            Some(demo::images::Loaded::BuiltIn) => {}
            None => return false,
        }
        true
    }

    /// 在离线演示会话中插入一条合成来信。
    pub fn simulate(&mut self) {
        if self.is_demo() {
            let room = self.room_mut();
            room.messages.push(demo::incoming(room));
            room.activity_ms = room.messages.last().map_or(0, |m| m.timestamp_ms);
            room.unread += 1;
            crate::preferences::incoming(self, self.selected);
        }
    }

    #[cfg(test)]
    pub fn send(&mut self, message: Message) -> bool {
        self.send_at(self.selected, message)
    }

    /// 返回成功表示可以清空编辑器；连接模式的送达回显仍由服务端驱动。
    pub fn send_at(&mut self, index: usize, mut message: Message) -> bool {
        // 只读历史库不允许本地假发送：直接拒绝并说明原因。
        if self.is_read_only() {
            self.status = "只读历史库不能发送消息".into();
            return false;
        }
        let Some(room) = self.rooms.get_mut(index) else {
            return false;
        };
        if let Some(bridge) = &mut self.bridge {
            if let Err(error) = bridge.send(room, &message) {
                self.status = error.into();
                return false;
            }
        } else {
            let now = Local::now();
            message.id = room.messages.last().map_or(1, |last| last.id + 1);
            message.timestamp_ms = now.timestamp_millis();
            message.time = now.format("%H:%M").to_string();
            message.mine = true;
            message.sender_id = 10001;
            message.color = 0x4760D9;
            message.author = "我".into();
            message.avatar = "我".into();
            if let Some(reply) = &room.reply {
                let body = if reply.text.is_empty() {
                    reply.file.as_deref().unwrap_or("[图片]")
                } else {
                    &reply.text
                };
                let author = reply.reply_author.as_deref().unwrap_or(&reply.author);
                message.quote_author = Some(author.to_owned());
                message.quote = Some(format!(
                    "{author}：{}",
                    body.chars().take(80).collect::<String>()
                ));
            }
            room.activity_ms = message.timestamp_ms;
            room.messages.push(message);
        }
        room.reply = None;
        room.mirror.changed();
        self.history.jump_to_end(room.id);
        true
    }
}
