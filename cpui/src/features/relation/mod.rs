//! QQ 关系网：从当前账号的房间与 directory 群成员缓存构图，在独立 CPUI 窗口中交互展示。
//! 数据与加载调度只在 UI 线程推进；绘制见 `view`，纯模型与布局见 `model`/`layout`。

pub mod interaction;
pub mod layout;
pub mod model;
pub mod state;
#[cfg(test)]
mod tests;
pub mod theme;
pub mod view;

use crate::directory::{self, Key, RosterState};
use crate::model::{Chat, Mode};
use crate::preferences::RelationNetworkSetting;
use cpui::{Options, Ui, Window};
use model::{RelationGraphBuilder, RelationMember, RelationRoom};
use state::RelationNetworkState;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// 同时进行的群成员请求上限。
pub const RELATION_MEMBER_LOAD_CONCURRENCY: usize = 12;
/// 加载全部时每新加载多少个群重建一次图谱。
pub const RELATION_REBUILD_GROUP_STEP: usize = 12;
/// 侧栏批量按钮一次排队的群数。
pub const RELATION_BATCH_GROUPS: usize = 10;

/// 视图操作产生的延迟动作，由 `show` 返回后统一应用到 Chat。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationAction {
    /// 用当前房间与成员缓存重建图。
    Rebuild,
    /// `None` 加载全部；`Some(n)` 只排队最多 n 个群。
    LoadGroups(Option<usize>),
    /// 停止继续排队，已在途请求照常落入 directory 缓存。
    StopLoad,
}

/// 群成员加载进度快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RelationProgress {
    pub rooms_len: usize,
    pub total_groups: usize,
    pub loaded_groups: usize,
    pub loading_groups: usize,
    pub pending_groups: usize,
    pub failed_groups: usize,
    /// 最近一个失败群的错误说明，供侧栏提示；无失败时为 None。
    pub failed_error: Option<&'static str>,
}

/// 进度条使用的已加载/总数与比例。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RelationMemberLoadProgress {
    pub loaded: usize,
    pub total: usize,
    pub ratio: f32,
}

impl RelationProgress {
    pub fn member_progress(&self) -> RelationMemberLoadProgress {
        let loaded = self.loaded_groups.min(self.total_groups);
        let ratio = if self.total_groups == 0 {
            0.0
        } else {
            loaded as f32 / self.total_groups as f32
        };
        RelationMemberLoadProgress {
            loaded,
            total: self.total_groups,
            ratio,
        }
    }
}

/// 鼠标拖动平移跟踪；CPUI 的 Response 不提供 drag_delta。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragButton {
    Primary,
    Middle,
}

#[derive(Debug, Clone, Copy)]
pub struct DragState {
    pub button: DragButton,
    pub last: (f32, f32),
    pub moved: bool,
}

/// 上次构图对应的数据指纹；目录修订号或房间/身份变化时失效。
#[derive(Debug, Clone, PartialEq, Eq)]
struct BuildStamp {
    account: usize,
    uid: Option<i64>,
    rooms_signature: u64,
    directory_revision: u64,
    include_unloaded: bool,
    mode: u8,
}

/// Chat 持有的关系网运行状态（窗口开关、绑定账号、加载进度与视图状态）。
pub struct Relation {
    pub state: RelationNetworkState,
    /// 当前绑定的 CPUI 账号序号。
    pub account: Option<usize>,
    /// 窗口已请求打开且尚未关闭；关闭后停止调度但保留用户筛选偏好。
    pub active: bool,
    /// 至少渲染过一帧，用于区分“刚打开尚未登记窗口”和“被系统关闭”。
    pub shown: bool,
    pub progress: RelationProgress,
    pub member_progress: RelationMemberLoadProgress,
    pub owner_label: String,
    pub mode: Mode,
    /// live 模式下当前绑定账号是否已确认登录身份。
    pub connected: bool,
    pub notice: String,
    pub drag: Option<DragState>,
    /// 上一帧画布在窗口中的矩形；CPUI Response 的 rect 滞后一帧，用于指针换算。
    pub canvas_rect: Option<cpui::Rect>,
    /// 当前加载轮次已派发过的群键，避免反复挑同一批失败群。
    attempted: HashSet<Key>,
    stamp: Option<BuildStamp>,
}

impl Default for Relation {
    fn default() -> Self {
        Self {
            state: RelationNetworkState::default(),
            account: None,
            active: false,
            shown: false,
            progress: RelationProgress::default(),
            member_progress: RelationMemberLoadProgress {
                loaded: 0,
                total: 0,
                ratio: 0.0,
            },
            owner_label: String::new(),
            mode: Mode::Demo,
            connected: false,
            notice: String::new(),
            drag: None,
            canvas_rect: None,
            attempted: HashSet::new(),
            stamp: None,
        }
    }
}

/// 固定窗口键；标题、尺寸与旧原生关系网窗口一致。
pub fn window() -> Window {
    Window::named("relation-network")
}

impl Relation {
    fn mode_code(mode: Mode) -> u8 {
        match mode {
            Mode::Demo => 0,
            Mode::ReadOnly => 1,
            Mode::Live => 2,
        }
    }

    fn clear_graph_state(&mut self) {
        self.state.clear_for_account();
        self.progress = RelationProgress::default();
        self.member_progress = self.progress.member_progress();
        self.stamp = None;
        self.drag = None;
        self.state.load_all_active = false;
        self.state.load_started_at = None;
        self.state.load_start_loaded_groups = 0;
        self.state.load_last_rebuild_loaded_groups = 0;
        self.attempted.clear();
    }

    fn bind(&mut self, chat: &Chat, account: Option<usize>) {
        self.clear_graph_state();
        self.account = account;
        self.canvas_rect = None;
        self.notice.clear();
        self.owner_label = account.map_or_else(String::new, |account| {
            chat.bridge
                .as_ref()
                .map(|bridge| bridge.account_label(account))
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| format!("账号 {account}"))
        });
    }

    fn sync_setting(&mut self, setting: RelationNetworkSetting) {
        if self.state.render_setting != setting {
            self.state.render_setting = setting;
            self.state.apply_auto_degrade();
        }
    }

    /// 停止继续排队（不取消已发出的协议请求）。
    fn stop_scheduling(&mut self) {
        if self.state.load_all_active {
            tracing::debug!("关系网群成员加载已由用户或窗口关闭停止");
        }
        self.state.load_all_active = false;
        self.state.load_started_at = None;
    }

    fn refresh_progress(&mut self, chat: &Chat, account: usize) {
        let progress = collect_progress(chat, account);
        self.progress = progress;
        self.member_progress = progress.member_progress();
    }

    /// 当前轮次尚未派发、需要加载的群；缺失优先于失败，且跳过本轮已尝试的群。
    fn unattempted_candidates(
        &self,
        chat: &Chat,
        account: usize,
        limit: usize,
    ) -> Vec<(usize, Key)> {
        let mut missing = Vec::new();
        let mut failed = Vec::new();
        for (index, room) in chat.rooms.iter().enumerate() {
            if room.account != account || !room.group || room.remote_id == 0 {
                continue;
            }
            let key = Key::of(room);
            if self.attempted.contains(&key) {
                continue;
            }
            match directory::roster_view(chat, key).state {
                RosterState::Missing => missing.push((index, key)),
                RosterState::Failed => failed.push((index, key)),
                RosterState::Loading | RosterState::Loaded => {}
            }
        }
        missing.into_iter().chain(failed).take(limit).collect()
    }

    fn has_loadable_groups(&self, chat: &Chat, account: usize) -> bool {
        chat.rooms.iter().any(|room| {
            room.account == account
                && room.group
                && room.remote_id != 0
                && matches!(
                    directory::roster_view(chat, Key::of(room)).state,
                    RosterState::Missing | RosterState::Failed
                )
        })
    }

    /// 派发候选并登记已尝试键；返回成功排队的数量与是否遇到派发错误。
    fn queue_groups(&mut self, chat: &mut Chat, candidates: Vec<(usize, Key)>) -> (usize, bool) {
        let mut queued = 0usize;
        let mut failed = false;
        for (index, key) in candidates {
            self.attempted.insert(key);
            match directory::retry_members(chat, index, true) {
                Ok(true) => queued += 1,
                Ok(false) => {}
                Err(error) => {
                    self.notice = format!("群成员请求失败: {error}");
                    tracing::warn!(error = %error, "关系网群成员请求失败");
                    failed = true;
                    break;
                }
            }
        }
        (queued, failed)
    }

    /// 从目录 Roster 状态与房间列表收集进度；只读/演示同样基于当前缓存。
    fn continue_loading(&mut self, chat: &mut Chat, account: usize) {
        let progress = collect_progress(chat, account);
        let slots = RELATION_MEMBER_LOAD_CONCURRENCY.saturating_sub(progress.loading_groups);
        if slots == 0 {
            return;
        }
        let candidates = self.unattempted_candidates(chat, account, slots);
        let (queued, failed) = self.queue_groups(chat, candidates);
        if queued > 0 && !failed {
            self.notice = format!("关系网已开始加载 {queued} 个群的成员列表");
        } else if !failed && !self.state.load_all_active && self.notice.is_empty() {
            self.notice = "关系网没有需要加载的群成员列表".into();
        }
        self.refresh_progress(chat, account);
    }

    fn start_load_all(&mut self, chat: &mut Chat, account: usize) {
        if !chat.is_live() {
            self.notice = match chat.mode() {
                Mode::ReadOnly => "只读历史库不能拉取群成员".into(),
                _ => "离线演示不连接 Bridge，成员来自示例数据".into(),
            };
            return;
        }
        if chat.account_uid(account).is_none() {
            self.notice = "该账号当前未连接，无法加载群成员".into();
            return;
        }
        self.refresh_progress(chat, account);
        self.state.load_all_active = true;
        self.state.load_started_at = Some(Instant::now());
        self.state.load_start_loaded_groups = self.progress.loaded_groups;
        self.state.load_last_rebuild_loaded_groups = self.progress.loaded_groups;
        self.notice.clear();
        // 显式加载全部开启新一轮：所有缺失与失败群各尝试一次，失败不自动无限重试。
        self.attempted.clear();
        self.continue_loading(chat, account);
        self.finish_if_idle(chat, account);
    }

    fn finish_if_idle(&mut self, chat: &Chat, account: usize) {
        let progress = self.progress;
        if self.state.load_all_active
            && progress.loading_groups == 0
            && progress.pending_groups == 0
            && self.unattempted_candidates(chat, account, 1).is_empty()
        {
            self.state.load_all_active = false;
            let started = self.state.load_started_at.take();
            let start_loaded = self.state.load_start_loaded_groups;
            self.state.load_last_rebuild_loaded_groups = progress.loaded_groups;
            self.notice = if progress.total_groups == 0 {
                "当前账号没有群聊".into()
            } else if progress.failed_groups > 0 {
                format!(
                    "群成员加载结束：成功 {} / {}，{} 个失败",
                    progress.loaded_groups, progress.total_groups, progress.failed_groups
                )
            } else {
                format!(
                    "群成员加载完成：{} / {}",
                    progress.loaded_groups, progress.total_groups
                )
            };
            tracing::debug!(
                account,
                loaded_groups = progress.loaded_groups,
                failed_groups = progress.failed_groups,
                newly_loaded = progress.loaded_groups.saturating_sub(start_loaded),
                elapsed_ms = started.map(|at| at.elapsed().as_millis()),
                "关系网群成员加载已完成"
            );
        }
    }

    fn start_batch(&mut self, chat: &mut Chat, account: usize, limit: usize) {
        if !chat.is_live() {
            self.notice = match chat.mode() {
                Mode::ReadOnly => "只读历史库不能拉取群成员".into(),
                _ => "离线演示不连接 Bridge，成员来自示例数据".into(),
            };
            return;
        }
        if chat.account_uid(account).is_none() {
            self.notice = "该账号当前未连接，无法加载群成员".into();
            return;
        }
        let progress = collect_progress(chat, account);
        let slots = RELATION_MEMBER_LOAD_CONCURRENCY
            .saturating_sub(progress.loading_groups)
            .min(limit);
        let mut candidates = if slots > 0 {
            self.unattempted_candidates(chat, account, slots)
        } else {
            Vec::new()
        };
        if slots > 0 && candidates.is_empty() && self.has_loadable_groups(chat, account) {
            // 本轮所有可加载群都已尝试：显式新批次开启新一轮，允许重试失败群。
            self.attempted.clear();
            candidates = self.unattempted_candidates(chat, account, slots);
        }
        let (queued, failed) = self.queue_groups(chat, candidates);
        if queued > 0 && !failed {
            self.notice = format!("关系网已开始加载 {queued} 个群的成员列表");
        } else if !failed {
            if slots == 0 && progress.loading_groups >= RELATION_MEMBER_LOAD_CONCURRENCY {
                self.notice = "当前加载请求已达并发上限，请稍后再试".into();
            } else {
                self.notice = "关系网没有需要加载的群成员列表".into();
            }
        }
        self.refresh_progress(chat, account);
    }

    fn tick_inner(&mut self, chat: &mut Chat, force: bool) {
        if !self.active {
            return;
        }
        self.sync_setting(chat.preferences.relation_network.clone());
        self.mode = chat.mode();
        let current = chat.rooms.get(chat.selected).map(|room| room.account);
        if self.account != current {
            self.bind(chat, current);
        }
        let Some(account) = self.account else {
            self.progress = RelationProgress::default();
            self.member_progress = self.progress.member_progress();
            return;
        };
        self.owner_label = chat
            .bridge
            .as_ref()
            .map(|bridge| bridge.account_label(account))
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| {
                if chat.is_live() {
                    format!("账号 {account}")
                } else if chat.is_read_only() {
                    "只读历史库".into()
                } else {
                    "离线演示".into()
                }
            });
        let uid = chat.account_uid(account);
        self.connected = chat.is_live() && uid.is_some();
        if chat.is_live() && uid.is_none() {
            // 实时模式下登录身份未确认/已断开：不把暂无归属的旧房间当成有效关系图。
            if !self.state.graph.nodes.is_empty() {
                self.state.clear_for_account();
            }
            self.progress = RelationProgress::default();
            self.member_progress = self.progress.member_progress();
            self.state.load_all_active = false;
            self.state.load_started_at = None;
            self.stamp = None;
            self.drag = None;
            return;
        }
        let rooms = collect_rooms(chat, account);
        let rooms_signature = rooms_signature(uid, &rooms);

        // 连接断开、账号身份变化或窗口关闭时停止继续派发。
        if self.state.load_all_active && (!chat.is_live() || uid.is_none()) {
            self.state.load_all_active = false;
            self.state.load_started_at = None;
            self.notice = "连接已断开，已停止加载群成员".into();
        }
        if self.state.load_all_active {
            self.continue_loading(chat, account);
            self.finish_if_idle(chat, account);
        } else {
            self.refresh_progress(chat, account);
        }

        let directory_revision = chat.directory.revision();
        let current_stamp = BuildStamp {
            account,
            uid,
            rooms_signature,
            directory_revision,
            include_unloaded: self.state.include_unloaded_groups,
            mode: Self::mode_code(self.mode),
        };
        let changed = force || self.stamp.as_ref() != Some(&current_stamp);
        if !changed {
            return;
        }
        let progress = self.progress;
        let finished = progress.loading_groups == 0 && progress.pending_groups == 0;
        let loaded_delta = progress
            .loaded_groups
            .saturating_sub(self.state.load_last_rebuild_loaded_groups);
        if self.state.load_all_active
            && !force
            && loaded_delta < RELATION_REBUILD_GROUP_STEP
            && !finished
        {
            return;
        }
        let members = collect_loaded_members(chat, account);
        let graph =
            RelationGraphBuilder::build(uid, &rooms, &members, self.state.include_unloaded_groups);
        let node_count = graph.nodes.len();
        let link_count = graph.links.len();
        let graph_total_groups = graph.total_group_count;
        self.state.replace_graph(graph);
        self.state.load_last_rebuild_loaded_groups = progress.loaded_groups;
        self.stamp = Some(current_stamp);
        tracing::debug!(
            account,
            node_count,
            link_count,
            loaded_groups = progress.loaded_groups,
            total_groups = progress.total_groups,
            graph_total_groups,
            include_unloaded_groups = self.state.include_unloaded_groups,
            "关系网图谱已重建"
        );
    }
}

fn clean_room_name(account: usize, room: &crate::model::Room) -> String {
    let prefix = format!("[{account}] ");
    room.name
        .strip_prefix(&prefix)
        .unwrap_or(&room.name)
        .to_string()
}

/// 演示数据的群 remote_id 为正数，真实协议为负数；构图统一用负数作为群键。
fn canonical_remote(room: &crate::model::Room) -> i64 {
    if room.group {
        -room.remote_id.abs()
    } else {
        room.remote_id
    }
}

fn collect_rooms(chat: &Chat, account: usize) -> Vec<RelationRoom> {
    chat.rooms
        .iter()
        .filter(|room| room.account == account && room.remote_id != 0)
        .filter(|room| room.group || room.remote_id > 0)
        .map(|room| RelationRoom {
            group: room.group,
            remote_id: canonical_remote(room),
            name: clean_room_name(account, room),
        })
        .collect()
}

fn collect_loaded_members(chat: &Chat, account: usize) -> HashMap<i64, Vec<RelationMember>> {
    let mut members = HashMap::new();
    for room in chat
        .rooms
        .iter()
        .filter(|room| room.account == account && room.group && room.remote_id != 0)
    {
        let view = directory::roster_view(chat, Key::of(room));
        if view.state == RosterState::Loaded {
            members.insert(
                canonical_remote(room),
                view.rows
                    .iter()
                    .map(|row| RelationMember {
                        user_id: row.user_id,
                        name: row.display_name().to_string(),
                        role: row.role.clone(),
                    })
                    .collect(),
            );
        }
    }
    members
}

fn collect_progress(chat: &Chat, account: usize) -> RelationProgress {
    let mut progress = RelationProgress::default();
    for room in chat.rooms.iter().filter(|room| room.account == account) {
        if room.remote_id == 0 {
            continue;
        }
        progress.rooms_len += 1;
        if !room.group {
            continue;
        }
        progress.total_groups += 1;
        let view = directory::roster_view(chat, Key::of(room));
        match view.state {
            RosterState::Loaded => progress.loaded_groups += 1,
            RosterState::Loading => progress.loading_groups += 1,
            RosterState::Failed => {
                progress.failed_groups += 1;
                progress.failed_error = view.error;
            }
            RosterState::Missing => progress.pending_groups += 1,
        }
    }
    progress
}

fn rooms_signature(uid: Option<i64>, rooms: &[RelationRoom]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut mix = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(uid.unwrap_or_default().to_string().as_bytes());
    for room in rooms {
        mix(&[u8::from(room.group)]);
        mix(room.remote_id.to_string().as_bytes());
        mix(room.name.as_bytes());
        mix(&[0]);
    }
    hash
}

/// 打开独立关系网窗口并绑定当前账号；已打开时由 CPUI 聚焦已有窗口。
pub fn open(ui: &mut Ui<'_>, chat: &mut Chat) {
    let mut relation = std::mem::take(&mut chat.relation);
    relation.active = true;
    if !ui.is_window_open(window()) {
        relation.shown = false;
    }
    chat.relation = relation;
    ui.open_window(
        window(),
        Options::new("QQ 关系网")
            .size(1120, 760)
            .min_size(760, 480)
            .locale(ui.locale()),
    );
    let mut relation = std::mem::take(&mut chat.relation);
    relation.tick_inner(chat, true);
    chat.relation = relation;
}

/// 每帧 update 调用：同步绑定账号、房间与 directory 缓存并按需重建图；关闭窗口后停止调度。
pub fn tick(chat: &mut Chat) {
    if !chat.relation.active {
        return;
    }
    let mut relation = std::mem::take(&mut chat.relation);
    relation.tick_inner(chat, false);
    chat.relation = relation;
}

/// 系统窗口关闭后停止加载调度并清理拖拽/悬停；保留用户筛选与窗口偏好。
pub fn sync_window(chat: &mut Chat, present: bool) {
    let mut relation = std::mem::take(&mut chat.relation);
    if relation.shown && !present {
        relation.active = false;
        relation.shown = false;
        relation.stop_scheduling();
        relation.drag = None;
        relation.state.hovered_node_id = None;
    }
    chat.relation = relation;
}

/// 账号断开/重连/注销：绑定该账号的关系网停止调度并清掉旧图与选择。
pub fn reset(chat: &mut Chat, account: usize) {
    let mut relation = std::mem::take(&mut chat.relation);
    if relation.account == Some(account) {
        relation.clear_graph_state();
        relation.notice = "连接已重置，关系网将在重连后刷新".into();
        relation.owner_label.clear();
    }
    chat.relation = relation;
}

fn apply_action(chat: &mut Chat, action: RelationAction) {
    let mut relation = std::mem::take(&mut chat.relation);
    let account = relation.account;
    match action {
        RelationAction::Rebuild => {
            if let Some(account) = account {
                relation.sync_setting(chat.preferences.relation_network.clone());
                relation.refresh_progress(chat, account);
                relation.tick_inner(chat, true);
            }
        }
        RelationAction::LoadGroups(limit) => {
            if let Some(account) = account {
                match limit {
                    None => relation.start_load_all(chat, account),
                    Some(limit) => relation.start_batch(chat, account, limit),
                }
            }
        }
        RelationAction::StopLoad => {
            relation.stop_scheduling();
            relation.notice = "已停止继续加载群成员".into();
            if let Some(account) = account {
                relation.refresh_progress(chat, account);
            }
        }
    }
    chat.relation = relation;
}

/// 绘制关系网窗口并应用视图产生的动作。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let mut relation = std::mem::take(&mut chat.relation);
    relation.shown = true;
    relation.sync_setting(chat.preferences.relation_network.clone());
    view::show(ui, &mut relation);
    let action = relation.state.pending_action.take();
    chat.relation = relation;
    if let Some(action) = action {
        apply_action(chat, action);
    }
}
