//! 收藏专属的本地覆盖范围、分组及逐项写入回执。

use super::{Browser, Favorite, Query};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt::Write as _};

/// 一次跨页加载的上限；到达后用户可继续，不把部分数据标成完整。
pub const SCAN_PAGES: usize = 50;
const BATCH_SIZE: usize = 10;
pub const GROUP_NAME_MAX: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupFilter {
    #[default]
    All,
    Starred,
    Ungrouped,
    Group(u32),
}

impl GroupFilter {
    pub fn id(self) -> Option<u32> {
        match self {
            Self::Group(id) => Some(id),
            _ => None,
        }
    }

    pub fn accepts(self, item: &Favorite) -> bool {
        match self {
            Self::All => true,
            Self::Starred => item.star_mark == Some(true),
            Self::Ungrouped => item.custom_group_id.unwrap_or_default() == 0,
            Self::Group(id) => item.custom_group_id == Some(id),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeOrder {
    #[default]
    Newest,
    Oldest,
}

pub fn number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse().ok())
}

pub fn time(item: &Favorite) -> Option<u64> {
    [&item.collect_time, &item.create_time]
        .into_iter()
        .flatten()
        .find_map(|value| number(value).filter(|time| *time > 0))
        .map(|time| {
            if time < 100_000_000_000 {
                time * 1_000
            } else {
                time
            }
        })
}

#[derive(Debug, Deserialize)]
pub struct Group {
    #[serde(rename = "custom_group_id")]
    pub id: u32,
    pub name: String,
}

#[derive(Default, PartialEq, Eq)]
pub enum Coverage {
    #[default]
    Unread,
    Partial,
    Complete,
    Interrupted(&'static str),
}

#[derive(Default)]
pub struct Catalog {
    pub coverage: Coverage,
    pub scan_left: usize,
    pub group: GroupFilter,
    pub order: TimeOrder,
    pub groups: Vec<Group>,
    pub groups_loaded: bool,
    pub group_error: Option<String>,
    pub manage_groups: bool,
    pub group_edit: Option<u32>,
    pub group_name: String,
    pub confirm_group_delete: Option<u32>,
    pub marked: BTreeSet<String>,
    pub batch_mode: bool,
    pub confirm_batch_delete: bool,
    pub move_group: Option<u32>,
}

impl Catalog {
    pub fn group_choices(&self) -> Vec<(u32, &str)> {
        std::iter::once((0, "未分组"))
            .chain(
                self.groups
                    .iter()
                    .map(|group| (group.id, group.name.as_str())),
            )
            .collect()
    }

    pub fn known_group(&self, id: u32) -> bool {
        id == 0 || (self.groups_loaded && self.groups.iter().any(|group| group.id == id))
    }

    pub fn accept_groups(&mut self, value: Value) -> Result<(), &'static str> {
        #[derive(Deserialize)]
        struct Response {
            #[serde(default)]
            customgroupinfo_list: Vec<Group>,
        }
        let data = serde_json::from_value::<Response>(value).map_err(|_| "收藏分组格式无效")?;
        let mut seen = BTreeSet::new();
        self.groups = data
            .customgroupinfo_list
            .into_iter()
            .filter(|group| group.id != 0 && seen.insert(group.id))
            .collect();
        self.groups_loaded = true;
        self.group_error = None;
        if self.group.id().is_some_and(|id| !self.known_group(id)) {
            self.group = GroupFilter::All;
        }
        if self.move_group.is_some_and(|id| !self.known_group(id)) {
            self.move_group = None;
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub enum FavoriteWrite {
    Star { cid: String, value: bool },
    SaveGroup { id: Option<u32>, name: String },
    DeleteGroup(u32),
    Batch(Batch),
}

impl FavoriteWrite {
    pub fn request(&self) -> Value {
        match self {
            Self::Star { cid, value } => {
                json!({"action":"edit", "cid":cid, "changes":{"star_mark":value}})
            }
            Self::SaveGroup { id: None, name } => json!({"action":"addGroup", "name":name.trim()}),
            Self::SaveGroup { id: Some(id), name } => {
                json!({"action":"editGroup", "groupId":id, "name":name.trim()})
            }
            Self::DeleteGroup(id) => json!({"action":"deleteGroup", "groupId":id}),
            Self::Batch(batch) => match batch.target {
                Some(group) => json!({"action":"move", "cid":batch.chunk(), "groupId":group}),
                None => json!({"action":"delete", "cid":batch.chunk()}),
            },
        }
    }

    pub fn validate(&self, browser: &Browser) -> Result<(), &'static str> {
        let has_item = |cid: &str| browser.favorites.iter().any(|item| item.cid == cid);
        let known_group = |id| browser.catalog.known_group(id);
        match self {
            Self::Star { cid, .. } if !has_item(cid) => Err("这条收藏已不在列表中，请刷新核对"),
            Self::SaveGroup { name, .. }
                if !(1..=GROUP_NAME_MAX).contains(&name.trim().chars().count()) =>
            {
                Err("请输入 1～100 字的分组名称")
            }
            Self::SaveGroup { id: Some(id), .. } | Self::DeleteGroup(id)
                if *id == 0 || !known_group(*id) =>
            {
                Err("请选择一个已读取的自定义分组")
            }
            Self::Batch(batch) if batch.target.is_some_and(|id| !known_group(id)) => {
                Err("目标分组不可用，请重新读取分组")
            }
            Self::Batch(batch)
                if batch.chunk().is_empty() || batch.chunk().iter().any(|id| !has_item(id)) =>
            {
                Err("所选收藏已不在列表中，请刷新核对")
            }
            _ => Ok(()),
        }
    }
}

/// 将批量写入拆成与 Electron 相同的十项小批；绝不自动重试已发出的写入。
#[derive(Clone, Debug)]
pub struct Batch {
    ids: Vec<String>,
    target: Option<u32>,
    offset: usize,
    confirmed: usize,
    refused: usize,
    unknown: usize,
    first_code: Option<i64>,
}

impl Batch {
    pub fn new(ids: impl IntoIterator<Item = String>, target: Option<u32>) -> Self {
        Self {
            ids: ids
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            target,
            offset: 0,
            confirmed: 0,
            refused: 0,
            unknown: 0,
            first_code: None,
        }
    }

    fn chunk(&self) -> &[String] {
        &self.ids[self.offset..(self.offset + BATCH_SIZE).min(self.ids.len())]
    }

    fn settle(mut self, browser: &mut Browser, result: Result<Value, String>) -> Option<Query> {
        let (results, reason) = match &result {
            Ok(value) => (value.get("results").and_then(Value::as_array), None),
            Err(error) => (None, Some(error.as_str())),
        };
        let mut deleted = false;
        let end = (self.offset + BATCH_SIZE).min(self.ids.len());
        for cid in &self.ids[self.offset..end] {
            // 缺项、重复或错误类型都不是成功证明；只采纳唯一、对应的结果。
            let code = results.and_then(|rows| item_code(rows, cid));
            match code {
                Some(0) => {
                    self.confirmed += 1;
                    browser.catalog.marked.remove(cid);
                    if let Some(group) = self.target {
                        browser.update_favorite(cid, |item| item.custom_group_id = Some(group));
                    } else {
                        deleted = true;
                        browser.favorites.retain(|item| item.cid != *cid);
                        if browser.selected.as_ref() == Some(cid) {
                            browser.selected = None;
                            browser.detail = None;
                        }
                    }
                }
                Some(code) => {
                    self.refused += 1;
                    self.first_code.get_or_insert(code);
                }
                None => self.unknown += 1,
            }
        }
        browser.catalog.confirm_batch_delete = false;
        browser.confirm_delete = false;
        if self.target.is_none() && (self.unknown > 0 || (deleted && browser.has_more)) {
            // 删除可能让服务端偏移前移，直接继续用旧游标会跳项。
            browser.has_more = false;
            browser.catalog.coverage =
                Coverage::Interrupted("删除后需刷新列表，才能继续加载余下收藏");
        }
        self.offset = end;
        if self.offset < self.ids.len() && results.is_some() && self.unknown == 0 {
            return Some(Query::FavoriteWrite(FavoriteWrite::Batch(self)));
        }
        self.report(browser, reason);
        None
    }

    fn report(self, browser: &mut Browser, reason: Option<&str>) {
        let action = if self.target.is_some() {
            "移动"
        } else {
            "删除"
        };
        let mut report = format!("已确认{action} {} 项", self.confirmed);
        if self.confirmed == self.ids.len() {
            browser.note = Some(report);
        } else {
            let _ = write!(
                report,
                "；失败 {} 项，未确认 {} 项，未提交 {} 项",
                self.refused,
                self.unknown,
                self.ids.len() - self.offset
            );
            if let Some(code) = self.first_code {
                let _ = write!(report, "（结果码 {code}）");
            }
            if let Some(reason) = reason {
                let _ = write!(report, "：{reason}");
            }
            if self.unknown > 0 {
                report.push_str("。未确认的条目请刷新核对后再操作。");
            }
            browser.error = Some(report);
        }
    }
}

fn item_code(rows: &[Value], key: &str) -> Option<i64> {
    let mut matches = rows.iter().filter(|row| match row.get("id") {
        Some(Value::String(id)) => id == key,
        Some(Value::Number(id)) => id.to_string() == key,
        _ => false,
    });
    let row = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    row.get("result")?.as_i64()
}

impl Browser {
    pub fn fail_favorite(&mut self, query: Query, reason: &str) {
        match query {
            Query::FavoriteWrite(FavoriteWrite::Batch(batch)) => batch.report(self, Some(reason)),
            Query::FavoriteGroups => {
                self.catalog.groups_loaded = false;
                self.catalog.group_error = Some(reason.to_owned());
            }
            Query::Favorites(_) => {
                self.stop_scan();
                self.catalog.coverage = Coverage::Interrupted("收藏列表未读取，覆盖不完整");
                if let Some(notice) = self.pending_notice.take() {
                    self.note = Some(notice);
                }
                self.pending_select = None;
                self.error = Some(reason.to_owned());
            }
            _ => self.error = Some(reason.to_owned()),
        }
    }

    pub fn start_scan(&mut self) -> Option<Query> {
        if !self.has_more || self.pending() || self.mutating() {
            return None;
        }
        self.catalog.scan_left = SCAN_PAGES;
        Some(Query::Favorites(self.next_offset))
    }

    pub fn stop_scan(&mut self) {
        self.catalog.scan_left = 0;
    }

    pub fn write_result(
        &mut self,
        action: FavoriteWrite,
        result: Result<Value, String>,
    ) -> Option<Query> {
        if let FavoriteWrite::Batch(batch) = action {
            return batch.settle(self, result.map_err(bridge_error));
        }
        let data = match result.map_err(bridge_error) {
            Ok(data) => data,
            Err(error) => {
                self.error = Some(error);
                return None;
            }
        };
        if data.get("success").and_then(Value::as_bool) == Some(false)
            || data
                .get("result")
                .and_then(Value::as_i64)
                .is_some_and(|code| code != 0)
        {
            self.error = Some("Bridge 报告收藏操作失败，请刷新核对".into());
            return None;
        }
        match action {
            FavoriteWrite::Star { cid, value } => {
                if let Some(results) = data.get("results")
                    && results.as_array().and_then(|rows| item_code(rows, &cid)) != Some(0)
                {
                    self.error = Some("星标操作未获确认，请刷新核对".into());
                    return None;
                }
                self.update_favorite(&cid, |item| item.star_mark = Some(value));
                self.note = Some(
                    if value {
                        "已添加星标"
                    } else {
                        "已取消星标"
                    }
                    .into(),
                );
            }
            FavoriteWrite::SaveGroup { id, .. } => {
                if id.is_some() {
                    self.note = Some("已重命名分组".into());
                } else {
                    self.note = Some("已创建分组".into());
                }
                self.catalog.group_edit = None;
                self.catalog.group_name.clear();
                self.catalog.groups_loaded = false;
                return Some(Query::FavoriteGroups);
            }
            FavoriteWrite::DeleteGroup(id) => {
                let confirmed = data.get("success").and_then(Value::as_bool) == Some(true)
                    && data.get("results").is_none_or(|rows| {
                        rows.as_array()
                            .and_then(|rows| item_code(rows, &id.to_string()))
                            == Some(0)
                    });
                if !confirmed {
                    self.error = Some("分组删除未获确认，请刷新核对".into());
                    return None;
                }
                self.catalog.confirm_group_delete = None;
                self.catalog.groups.retain(|group| group.id != id);
                if self.catalog.group == GroupFilter::Group(id) {
                    self.catalog.group = GroupFilter::All;
                }
                if self.catalog.move_group == Some(id) {
                    self.catalog.move_group = None;
                }
                if self.draft.group == id {
                    self.draft.group = 0;
                }
                self.catalog.group_edit = None;
                self.catalog.group_name.clear();
                self.pending_notice = Some("已删除分组".into());
                return Some(Query::Favorites(0));
            }
            FavoriteWrite::Batch(_) => unreachable!("批量回执已单独处理"),
        }
        None
    }

    fn update_favorite(&mut self, cid: &str, mut change: impl FnMut(&mut Favorite)) {
        if let Some(item) = self.favorites.iter_mut().find(|item| item.cid == cid) {
            change(item);
        }
        if let Some(detail) = self
            .detail
            .as_mut()
            .filter(|detail| detail.collection.cid == cid)
        {
            change(&mut detail.collection);
        }
    }
}

/// 无回执不等价于“不支持”；保留原始原因，并给旧 Bridge 提供可执行的检查方向。
pub fn bridge_error(mut error: String) -> String {
    let folded = error.to_ascii_lowercase();
    if folded.contains("timed out") || folded.contains("timeout") || error.contains("超时") {
        error.push_str("。请检查连接；旧版 Bridge 可能未实现收藏接口。");
    }
    error
}
