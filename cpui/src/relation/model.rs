//! QQ 关系网的数据模型与从房间/成员数据构建图谱的逻辑。
//!
//! 纯数据与纯函数：节点/连线定义、成员数换算的视觉尺寸、群节点颜色渐变，
//! 以及 `RelationGraphBuilder` 分步构建。界面状态与绘制见 `state` 与 `view`。

use std::collections::{HashMap, HashSet};

/// 关系网输入的最小房间信息；由 CPUI 会话映射，不绑定旧 egui 房间类型。
#[derive(Debug, Clone)]
pub struct RelationRoom {
    pub group: bool,
    /// 协议房间号：群为负数，私聊为正数。
    pub remote_id: i64,
    pub name: String,
}

/// 关系网输入的最小成员信息；来自 directory 的只读 Roster 视图。
#[derive(Debug, Clone)]
pub struct RelationMember {
    pub user_id: i64,
    pub name: String,
    pub role: String,
}

/// 与 UI 框架无关的 8 位 RGB 颜色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb8 {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// 关系网中节点的分类。
///
/// 分类决定节点的固定颜色、在列表中的排序层级，以及筛选开关对应的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RelationNodeKind {
    /// 登录用户自己。
    SelfUser,
    /// 私聊会话中的好友。
    Friend,
    /// 与自己在两个及以上共同群出现的用户。
    Acquaintance,
    /// 仅同在一个群的用户。
    Stranger,
    /// 群聊。
    Group,
}

impl RelationNodeKind {
    /// 返回该类型在界面上展示的中文名称。
    pub fn label(self) -> &'static str {
        match self {
            Self::SelfUser => "自己",
            Self::Friend => "好友",
            Self::Acquaintance => "共同群好友",
            Self::Stranger => "仅同群",
            Self::Group => "群",
        }
    }

    /// 返回该类型的固定填充颜色（群节点除外，群节点颜色随成员数变化）。
    pub fn color(self) -> Rgb8 {
        match self {
            Self::SelfUser => Rgb8::new(255, 215, 0),
            Self::Friend => Rgb8::new(74, 144, 217),
            Self::Acquaintance => Rgb8::new(135, 206, 235),
            Self::Stranger => Rgb8::new(176, 196, 222),
            Self::Group => Rgb8::new(231, 76, 60),
        }
    }
}

/// 关系网中的单个节点，可能是用户或群。
///
/// 节点的 `value` 表示关联数（相连的边数量），`radius` 与 `size_level` 由 `value`
/// 或群成员数换算得到，用于绘制时的视觉大小。
#[derive(Debug, Clone)]
pub struct RelationNode {
    /// 稳定节点 ID：用户为 `u:{qq}`，群为 `g:{群号}`。
    pub id: String,
    /// 展示名称（群名或昵称，为空时回退为 ID）。
    pub name: String,
    /// 节点分类。
    pub kind: RelationNodeKind,
    /// 关联数（相连的边数量）。
    pub value: usize,
    /// 绘制半径（像素）。
    pub radius: f32,
    /// 尺寸档位（0 到 4），用于分档的视觉强调。
    pub size_level: u8,
    /// 用户节点的 QQ 号。
    pub qq: Option<i64>,
    /// 群节点的群号（正数）。
    pub group_id: Option<i64>,
    /// 群节点的已知成员数；未加载成员列表时为 `None`。
    pub member_count: Option<usize>,
    /// 与该用户共同所在的群数量。
    pub common_group_count: usize,
    /// 群内身份（群主/管理员等），仅群成员节点有值。
    pub role: String,
}

impl RelationNode {
    /// 创建用户节点；初始关联数为 0，尺寸在 `finalize` 时统一换算。
    fn new_user(user_id: i64, name: String, kind: RelationNodeKind) -> Self {
        Self {
            id: format!("u:{user_id}"),
            name,
            kind,
            value: 0,
            radius: 8.0,
            size_level: 0,
            qq: Some(user_id),
            group_id: None,
            member_count: None,
            common_group_count: 0,
            role: String::new(),
        }
    }

    /// 由房间创建群节点；群名为空时回退为群号。
    fn new_group(room: &RelationRoom, member_count: Option<usize>) -> Self {
        let group_id = -room.remote_id;
        Self {
            id: format!("g:{group_id}"),
            name: if room.name.trim().is_empty() {
                group_id.to_string()
            } else {
                room.name.clone()
            },
            kind: RelationNodeKind::Group,
            value: 0,
            radius: 8.0,
            size_level: 0,
            qq: None,
            group_id: Some(group_id),
            member_count,
            common_group_count: 0,
            role: String::new(),
        }
    }

    /// 按关联数（群节点用成员数）换算绘制半径与尺寸档位。
    ///
    /// 使用对数归一化：QQ 群人数跨度极大，线性映射会让绝大多数节点
    /// 挤在最小尺寸附近；半径钳制在 8 到 44 像素之间。
    fn update_size(&mut self) {
        let min_size = 8.0_f32;
        let max_size = 44.0_f32;
        let max_value = 50_000.0_f32;
        let value = self
            .member_count
            .filter(|_| self.kind == RelationNodeKind::Group)
            .unwrap_or(self.value)
            .max(self.value) as f32;

        self.radius = if value <= 0.0 {
            min_size
        } else {
            let normalized = ((value + 1.0).ln() / (max_value + 1.0).ln()).powf(0.7);
            (min_size + (max_size - min_size) * normalized).clamp(min_size, max_size)
        };

        self.size_level = if value < 10.0 {
            0
        } else if value < 100.0 {
            1
        } else if value < 1_000.0 {
            2
        } else if value < 10_000.0 {
            3
        } else {
            4
        };
    }

    /// 判断节点是否匹配搜索关键词。
    ///
    /// 空关键词视为匹配全部；否则按昵称、QQ 号或群号做不区分大小写的包含匹配。
    pub fn matches_query(&self, query: &str) -> bool {
        query.is_empty()
            || self.name.to_lowercase().contains(query)
            || self.qq.is_some_and(|qq| qq.to_string().contains(query))
            || self
                .group_id
                .is_some_and(|group_id| group_id.to_string().contains(query))
    }

    /// 返回节点在关系图中的实际填充颜色。
    ///
    /// 普通用户仍沿用类型固定色；群节点在已知成员数时使用人数渐变，未加载成员列表的
    /// 群保持基础红色，避免把“人数未知”误表现为人数很少。
    pub fn color(&self) -> Rgb8 {
        if self.kind == RelationNodeKind::Group {
            relation_group_color(self.member_count)
        } else {
            self.kind.color()
        }
    }
}

/// 按群成员数量生成由亮红到深红的连续渐变。
///
/// QQ 群人数跨度很大，直接线性映射会让绝大多数群挤在渐变起点，因此使用对数归一化；
/// 50,000 人及以上封顶，避免异常数据产生超出预期的颜色。
pub fn relation_group_color(member_count: Option<usize>) -> Rgb8 {
    let Some(member_count) = member_count else {
        return RelationNodeKind::Group.color();
    };
    let normalized = ((member_count as f32 + 1.0).ln() / (50_000.0_f32 + 1.0).ln()).clamp(0.0, 1.0);
    let interpolate = |light: u8, dark: u8| {
        (f32::from(light) + (f32::from(dark) - f32::from(light)) * normalized).round() as u8
    };
    Rgb8::new(
        interpolate(255, 165),
        interpolate(112, 28),
        interpolate(92, 42),
    )
}

/// 关系网中的一条连线，连接两个节点 ID。
///
/// 连线无方向，存储时统一按 ID 字典序去重。
#[derive(Debug, Clone)]
pub struct RelationLink {
    /// 一端节点 ID。
    pub source: String,
    /// 另一端节点 ID。
    pub target: String,
}

/// 关系网的完整数据：节点、连线以及用于快速查询的索引。
///
/// `node_index` 把节点 ID 映射到 `nodes` 中的下标；`group_node_indices` 单独保存所有
/// 群节点的下标，便于侧边栏群列表直接遍历。
#[derive(Debug, Clone, Default)]
pub struct RelationGraph {
    /// 全部节点，已按类型层级与关联数排序。
    pub nodes: Vec<RelationNode>,
    /// 全部无向连线，已按端点 ID 排序。
    pub links: Vec<RelationLink>,
    /// 节点 ID 到 `nodes` 下标的映射。
    pub node_index: HashMap<String, usize>,
    /// 所有群节点在 `nodes` 中的下标，供群列表直接遍历。
    pub group_node_indices: Vec<usize>,
    /// 各类型节点数量统计。
    pub node_counts: RelationNodeCounts,
    /// 已加载成员列表的群数（用于“加载进度”展示）。
    pub loaded_group_count: usize,
    /// 房间列表中的群总数。
    pub total_group_count: usize,
}

impl RelationGraph {
    /// 返回当前图谱中各类型节点的数量统计。
    pub fn node_counts(&self) -> RelationNodeCounts {
        self.node_counts
    }
}

/// 各类型节点的数量统计，用于侧边栏展示与筛选行计数。
#[derive(Debug, Clone, Copy, Default)]
pub struct RelationNodeCounts {
    /// 自己节点数量。
    pub self_user: usize,
    /// 好友节点数量。
    pub friend: usize,
    /// 共同群好友节点数量。
    pub acquaintance: usize,
    /// 仅同群节点数量。
    pub stranger: usize,
    /// 群节点数量。
    pub group: usize,
}

/// 关系网各类型节点的显示开关。
///
/// 这些开关对应侧边栏“显示选项”中的复选框，决定哪些类型的节点参与布局与绘制。
#[derive(Debug, Clone)]
pub struct RelationGraphOptions {
    /// 是否显示自己。
    pub show_self_user: bool,
    /// 是否显示好友。
    pub show_friends: bool,
    /// 是否显示共同群好友。
    pub show_acquaintances: bool,
    /// 是否显示仅同群的用户。
    pub show_strangers: bool,
    /// 是否显示群。
    pub show_groups: bool,
}

impl Default for RelationGraphOptions {
    fn default() -> Self {
        Self {
            show_self_user: true,
            show_friends: true,
            show_acquaintances: true,
            show_strangers: false,
            show_groups: true,
        }
    }
}

impl RelationGraphOptions {
    /// 判断给定节点类型当前是否允许显示。
    pub fn allows(&self, kind: RelationNodeKind) -> bool {
        match kind {
            RelationNodeKind::SelfUser => self.show_self_user,
            RelationNodeKind::Friend => self.show_friends,
            RelationNodeKind::Acquaintance => self.show_acquaintances,
            RelationNodeKind::Stranger => self.show_strangers,
            RelationNodeKind::Group => self.show_groups,
        }
    }
}

/// 关系网构建器，从房间列表与群成员数据逐步组装出 [`RelationGraph`]。
///
/// 先放入“自己”、私聊好友和群，再补充群成员并据此修正节点类型，最后统一排序、
/// 计算尺寸与统计信息。
#[derive(Debug, Default)]
pub struct RelationGraphBuilder {
    nodes: HashMap<String, RelationNode>,
    links: HashMap<(String, String), RelationLink>,
    user_group_map: HashMap<i64, HashSet<i64>>,
    friend_ids: HashSet<i64>,
    login_user_id: Option<i64>,
}

impl RelationGraphBuilder {
    /// 根据登录用户、房间列表与群成员数据构建关系网。
    ///
    /// `include_unloaded_groups` 为 `false` 时会跳过尚未加载成员列表的群，
    /// 避免图谱中出现没有连线的孤立群节点。
    pub fn build(
        login_user_id: Option<i64>,
        rooms: &[RelationRoom],
        group_members_by_room: &HashMap<i64, Vec<RelationMember>>,
        include_unloaded_groups: bool,
    ) -> RelationGraph {
        let mut builder = Self {
            login_user_id,
            ..Self::default()
        };
        builder.add_self_user();
        builder.add_private_rooms(rooms);
        builder.add_groups(rooms, group_members_by_room, include_unloaded_groups);
        builder.add_group_members(group_members_by_room);
        builder.finalize(rooms, group_members_by_room)
    }

    /// 放入“自己”节点；未拿到登录 QQ 时跳过。
    fn add_self_user(&mut self) {
        let Some(user_id) = self.login_user_id else {
            return;
        };
        let node = RelationNode::new_user(user_id, "我".to_string(), RelationNodeKind::SelfUser);
        self.nodes.insert(node.id.clone(), node);
    }

    /// 放入全部私聊房间为好友节点，并与自己连边。
    fn add_private_rooms(&mut self, rooms: &[RelationRoom]) {
        for room in rooms
            .iter()
            .filter(|room| !room.group && room.remote_id > 0)
        {
            let user_id = room.remote_id;
            self.friend_ids.insert(user_id);
            let node = RelationNode::new_user(
                user_id,
                if room.name.trim().is_empty() {
                    user_id.to_string()
                } else {
                    room.name.clone()
                },
                RelationNodeKind::Friend,
            );
            self.nodes.entry(node.id.clone()).or_insert(node);
            if let Some(login_user_id) = self.login_user_id {
                self.add_link(format!("u:{login_user_id}"), format!("u:{user_id}"));
            }
        }
    }

    /// 放入全部群节点并与自己连边。
    ///
    /// `include_unloaded_groups` 为 `false` 时跳过尚未加载成员列表的群，
    /// 避免出现没有连线的孤立群节点。
    fn add_groups(
        &mut self,
        rooms: &[RelationRoom],
        group_members_by_room: &HashMap<i64, Vec<RelationMember>>,
        include_unloaded_groups: bool,
    ) {
        for room in rooms.iter().filter(|room| room.group && room.remote_id < 0) {
            if !include_unloaded_groups && !group_members_by_room.contains_key(&room.remote_id) {
                continue;
            }
            let member_count = group_members_by_room.get(&room.remote_id).map(Vec::len);
            let node = RelationNode::new_group(room, member_count);
            let group_id = node.group_id.unwrap_or_default();
            self.nodes.entry(node.id.clone()).or_insert(node);

            if let Some(login_user_id) = self.login_user_id {
                self.user_group_map
                    .entry(login_user_id)
                    .or_default()
                    .insert(group_id);
                self.add_link(format!("u:{login_user_id}"), format!("g:{group_id}"));
            }
        }
    }

    /// 遍历已加载的群成员，补齐用户节点、修正类型并与群连边。
    ///
    /// 类型判定优先级：好友 > 共同群好友（共同群数 ≥ 2）> 仅同群；
    /// 已判定为好友的节点不被后续覆盖。自己不计入成员节点。
    fn add_group_members(&mut self, group_members_by_room: &HashMap<i64, Vec<RelationMember>>) {
        for (&room_id, members) in group_members_by_room {
            if room_id >= 0 {
                continue;
            }
            let group_id = -room_id;
            let group_node_id = format!("g:{group_id}");
            if !self.nodes.contains_key(&group_node_id) {
                continue;
            }

            for member in members {
                let user_id = member.user_id;
                let user_node_id = format!("u:{user_id}");
                self.user_group_map
                    .entry(user_id)
                    .or_default()
                    .insert(group_id);

                if Some(user_id) != self.login_user_id {
                    let kind = if self.friend_ids.contains(&user_id) {
                        RelationNodeKind::Friend
                    } else if self
                        .user_group_map
                        .get(&user_id)
                        .is_some_and(|groups| groups.len() >= 2)
                    {
                        RelationNodeKind::Acquaintance
                    } else {
                        RelationNodeKind::Stranger
                    };

                    let name = member.name.as_str();
                    let name = if name.trim().is_empty() {
                        user_id.to_string()
                    } else {
                        name.to_string()
                    };
                    let node = self
                        .nodes
                        .entry(user_node_id.clone())
                        .or_insert_with(|| RelationNode::new_user(user_id, name, kind));

                    if node.kind != RelationNodeKind::Friend {
                        node.kind = kind;
                    }
                    if node.name == user_id.to_string() && !member.name.trim().is_empty() {
                        node.name = member.name.clone();
                    }
                    if !member.role.trim().is_empty() {
                        node.role = member.role.clone();
                    }
                }

                self.add_link(group_node_id.clone(), user_node_id);
            }
        }
    }

    /// 添加一条无向边：端点按 ID 字典序存储以便去重，两端关联数各加一。
    fn add_link(&mut self, source: String, target: String) {
        if source == target {
            return;
        }
        let key = if source <= target {
            (source.clone(), target.clone())
        } else {
            (target.clone(), source.clone())
        };
        if self.links.contains_key(&key) {
            return;
        }
        if let Some(node) = self.nodes.get_mut(&source) {
            node.value += 1;
        }
        if let Some(node) = self.nodes.get_mut(&target) {
            node.value += 1;
        }
        self.links.insert(key, RelationLink { source, target });
    }

    /// 收尾：计算共同群数与尺寸，按“类型层级 → 关联数 → 名称”排序，
    /// 建立 ID 下标映射并统计各类型数量。
    fn finalize(
        mut self,
        rooms: &[RelationRoom],
        group_members_by_room: &HashMap<i64, Vec<RelationMember>>,
    ) -> RelationGraph {
        for node in self.nodes.values_mut() {
            if let Some(qq) = node.qq {
                node.common_group_count = self.user_group_map.get(&qq).map_or(0, HashSet::len);
            }
            node.update_size();
        }

        let mut nodes: Vec<_> = self.nodes.into_values().collect();
        nodes.sort_by(|left, right| {
            node_kind_order(left.kind)
                .cmp(&node_kind_order(right.kind))
                .then_with(|| right.value.cmp(&left.value))
                .then_with(|| left.name.cmp(&right.name))
        });

        let mut links: Vec<_> = self.links.into_values().collect();
        links.sort_by(|left, right| {
            left.source
                .cmp(&right.source)
                .then_with(|| left.target.cmp(&right.target))
        });
        let node_index = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id.clone(), index))
            .collect();
        let group_node_indices = nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| (node.kind == RelationNodeKind::Group).then_some(index))
            .collect();
        let mut node_counts = RelationNodeCounts::default();
        for node in &nodes {
            match node.kind {
                RelationNodeKind::SelfUser => node_counts.self_user += 1,
                RelationNodeKind::Friend => node_counts.friend += 1,
                RelationNodeKind::Acquaintance => node_counts.acquaintance += 1,
                RelationNodeKind::Stranger => node_counts.stranger += 1,
                RelationNodeKind::Group => node_counts.group += 1,
            }
        }

        RelationGraph {
            nodes,
            links,
            node_index,
            group_node_indices,
            node_counts,
            loaded_group_count: group_members_by_room.keys().filter(|id| **id < 0).count(),
            total_group_count: rooms
                .iter()
                .filter(|room| room.group && room.remote_id < 0)
                .count(),
        }
    }
}

/// 返回节点类型的排序层级，用于让同类节点在列表与布局中保持相邻。
///
/// 顺序为：自己 < 好友 < 共同群好友 < 仅同群 < 群。
pub fn node_kind_order(kind: RelationNodeKind) -> u8 {
    match kind {
        RelationNodeKind::SelfUser => 0,
        RelationNodeKind::Friend => 1,
        RelationNodeKind::Acquaintance => 2,
        RelationNodeKind::Stranger => 3,
        RelationNodeKind::Group => 4,
    }
}
