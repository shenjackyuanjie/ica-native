//! QQ 收藏工作区：账户工具栏、筛选与分页列表，以及独立的新建／详情区域。

mod groups;
mod inspector;

#[cfg(test)]
mod tests;

use crate::features::resources::browse::favorites::{
    Batch, Coverage, FavoriteWrite, GroupFilter, SCAN_PAGES, TimeOrder,
};
use crate::features::resources::browse::{Browser, Favorite, FavoriteFilter, Owner, Query};
use crate::features::resources::{Action, Resources, owner_label};
use cpui::{IconName, Ui};

const FILTERS: [FavoriteFilter; 9] = [
    FavoriteFilter::All,
    FavoriteFilter::Text,
    FavoriteFilter::Link,
    FavoriteFilter::Image,
    FavoriteFilter::Audio,
    FavoriteFilter::Video,
    FavoriteFilter::File,
    FavoriteFilter::Location,
    FavoriteFilter::Rich,
];

pub fn show(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    owner: Option<Owner>,
    accounts: &[(usize, String)],
    online: bool,
    actions: &mut Vec<Action>,
) {
    let browse = &mut resources.favorites;
    // 已排队的后续页／批次也占用请求槽，不与同一帧的按钮竞争。
    let ready =
        online && owner.is_some() && !browse.pending() && !browse.mutating() && actions.is_empty();
    let theme = ui.theme();
    let width = ui.available_width();
    let wide = width >= (46.0 * theme.font_size).max(680.0);
    // 滚动位置、搜索框焦点等界面状态不跨账号或登录代际复用。
    let scope = owner.map(|owner| (owner.account, owner.uin));
    ui.key(("favorites", scope), |ui| {
        ui.column().fill().gap(10).children(|ui| {
            toolbar(
                ui,
                browse,
                owner_label(owner, accounts),
                online,
                ready,
                actions,
            );
            if let Some(error) = &browse.error {
                ui.text(error)
                    .text_sm()
                    .text_color(theme.danger)
                    .line_clamp(2)
                    .w_fill()
                    .tooltip(error);
            }
            if let Some(note) = &browse.note {
                ui.text(note)
                    .text_sm()
                    .muted()
                    .line_clamp(2)
                    .w_fill()
                    .tooltip(note);
            }
            if browse.catalog.manage_groups {
                groups::show(ui, browse, ready, actions);
            } else if wide {
                let list_width = ((width - 12.0) * 0.46).min(500.0);
                ui.row().fill().gap(12).children(|ui| {
                    ui.column().w(list_width).h_fill().children(|ui| {
                        list(ui, browse, ready, actions);
                    });
                    inspector::show(ui, browse, ready, false, actions);
                });
            } else if browse.composing || browse.detail.is_some() {
                // 窄窗口中让详情或编辑器占据整个内容区，长正文与表单仍可滚动。
                inspector::show(ui, browse, ready, true, actions);
            } else {
                list(ui, browse, ready, actions);
            }
        });
    });
}

fn toolbar(
    ui: &mut Ui<'_>,
    browse: &mut Browser,
    account: Option<&str>,
    online: bool,
    ready: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    ui.column()
        .w_fill()
        .p(12)
        .gap(6)
        .rounded(10)
        .bg(theme.surface)
        .border(1, theme.border)
        .children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.icon(IconName::Bookmark)
                    .size(20)
                    .text_color(theme.accent);
                ui.heading("收藏库").w_fill().truncate();
                if ui
                    .button("读取／刷新收藏")
                    .icon(IconName::Refresh)
                    .outline()
                    .small()
                    .disabled(!ready)
                    .clicked()
                {
                    actions.push(Action::Query(Query::Favorites(0)));
                }
                if ui
                    .button("分组管理")
                    .outline()
                    .small()
                    .disabled(!ready || browse.composing || browse.catalog.manage_groups)
                    .clicked()
                {
                    browse.catalog.manage_groups = true;
                    if !browse.catalog.groups_loaded {
                        actions.push(Action::Query(Query::FavoriteGroups));
                    }
                }
                if ui
                    .button("新建收藏")
                    .icon(IconName::Plus)
                    .primary()
                    .small()
                    .disabled(!ready || browse.composing || browse.catalog.manage_groups)
                    .clicked()
                {
                    browse.open_composer();
                }
            });
            let status = if !online {
                Some("未连接")
            } else if browse.mutating() {
                Some("正在提交…")
            } else if browse.pending() {
                Some("查询中…")
            } else {
                None
            };
            let account = format!("查询账号：{}", account.unwrap_or("暂无可用账号"));
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text(&account)
                    .text_sm()
                    .muted()
                    .w_fill()
                    .truncate()
                    .tooltip(&account);
                if let Some(status) = status {
                    ui.badge(status);
                }
            });
        });
}

fn list(ui: &mut Ui<'_>, browse: &mut Browser, ready: bool, actions: &mut Vec<Action>) {
    let theme = ui.theme();
    ui.column().fill().rounded(10).bg(theme.surface).border(1, theme.border).children(|ui| {
        ui.column().w_fill().p(8).gap(6).children(|ui| {
            ui.text_input(&mut browse.query).icon(IconName::Search).clearable()
                .placeholder("搜索摘要、来源或收藏编号").aria_label("搜索收藏").max_length(120).w_fill();
            ui.row().w_fill().gap(6).children(|ui| {
                let filters = FILTERS.map(|filter| (filter, filter.label()));
                ui.select(&mut browse.filter, &filters).w_fill().aria_label("收藏筛选类型");
                let mut groups = vec![(GroupFilter::All, "全部分组"), (GroupFilter::Starred, "星标"), (GroupFilter::Ungrouped, "未分组")];
                groups.extend(browse.catalog.groups.iter().map(|group| (GroupFilter::Group(group.id), group.name.as_str())));
                ui.select(&mut browse.catalog.group, &groups).w_fill().aria_label("收藏分组筛选");
                ui.select(&mut browse.catalog.order, &[(TimeOrder::Newest, "最新在前"), (TimeOrder::Oldest, "最早在前")])
                    .w_fill().aria_label("收藏时间排序");
            });
            if browse.catalog.batch_mode {
                batch_bar(ui, browse, ready && !browse.composing, actions);
            }
        });
        ui.row().w_fill().h(1).bg(theme.border);
        let total = browse.favorites.len();
        let rows = browse.visible();
        let matched = rows.len();
        let mut toggle = None;
        if rows.is_empty() {
            let (icon, title, hint) = if browse.pending() && total == 0 {
                (IconName::Refresh, "正在读取收藏", "查询结果将在这里显示。")
            } else if total > 0 || browse.catalog.coverage == Coverage::Partial {
                (IconName::Search, "已读取范围没有匹配项", "可调整筛选，或继续加载以扩大检索范围。")
            } else {
                (IconName::Bookmark, "暂无可显示的收藏", "连接账号后，可读取现有收藏或新建一条。")
            };
            empty(ui, icon, title, hint);
        } else {
            ui.scroll().fill().p(6).gap(4).scrollbar_gutter().children(|ui| {
                for item in rows {
                    let selected = browse.selected.as_deref() == Some(item.cid.as_str());
                    ui.key(&item.cid, |ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            if browse.catalog.batch_mode {
                                let mut marked = browse.catalog.marked.contains(&item.cid);
                                let was_marked = marked;
                                if ready && !browse.catalog.confirm_batch_delete {
                                    ui.checkbox(&mut marked, "").aria_label(format!("选中收藏：{}", item.summary_text()));
                                    if was_marked != marked {
                                        toggle = Some((item.cid.clone(), marked));
                                    }
                                } else {
                                    ui.text(if marked { "☑" } else { "☐" });
                                }
                            }
                            if favorite_row(ui, item, selected, ready && !browse.composing) {
                                actions.push(Action::Query(Query::Detail(item.cid.clone())));
                            }
                        });
                    });
                }
            });
        }
        if let Some((cid, marked)) = toggle {
            if marked {
                browse.catalog.marked.insert(cid);
            } else {
                browse.catalog.marked.remove(&cid);
            }
        }
        ui.row().w_fill().h(1).bg(theme.border);
        ui.column().w_fill().p(8).gap(4).children(|ui| {
            let scope = match browse.catalog.coverage {
                Coverage::Unread => "尚未读取收藏",
                Coverage::Partial => "只检索和排序已加载条目，仍有未读取页",
                Coverage::Complete => "已读完 Bridge 返回的分页范围",
                Coverage::Interrupted(reason) => reason,
            };
            ui.text(format!("命中 {matched} / 已加载 {total} 条 · {scope}")).text_sm().muted().line_clamp(2).w_fill();
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if !browse.catalog.batch_mode && ui.button("批量管理").outline().small().disabled(!ready || total == 0).clicked() {
                    browse.catalog.batch_mode = true;
                }
                if browse.catalog.scan_left > 0 {
                    if ui.button("停止跨页加载").outline().small().clicked() {
                        browse.stop_scan();
                        actions.retain(|action| !matches!(action, Action::Query(Query::Favorites(offset)) if *offset > 0));
                        browse.note = Some("已停止继续翻页；已发出的页面仍会接收，结果可能不完整".into());
                    }
                } else if browse.has_more {
                    if ui.button("加载更多").outline().small().disabled(!ready).clicked() {
                        actions.push(Action::Query(Query::Favorites(browse.next_offset)));
                    }
                    if ui.button("跨页检索").outline().small().disabled(!ready)
                        .tooltip(format!("从下一页开始，在本机检索，最多读取 {SCAN_PAGES} 页，可停止")).clicked() {
                        actions.push(Action::FavoriteScan);
                    }
                }
            });
        });
    });
}

fn batch_bar(ui: &mut Ui<'_>, browse: &mut Browser, ready: bool, actions: &mut Vec<Action>) {
    let danger = ui.theme().danger;
    let catalog = &mut browse.catalog;
    let count = catalog.marked.len();
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(format!("已选 {count} 项（含隐藏项）"))
            .text_sm()
            .w_fill()
            .truncate();
        if catalog.confirm_batch_delete {
            if ui.button("取消").ghost().small().clicked() {
                catalog.confirm_batch_delete = false;
            }
            if ui
                .button("确认批量删除")
                .danger()
                .small()
                .disabled(!ready || count == 0)
                .clicked()
            {
                let batch = Batch::new(catalog.marked.iter().cloned(), None);
                actions.push(Action::Query(Query::FavoriteWrite(FavoriteWrite::Batch(
                    batch,
                ))));
            }
        } else {
            if ui
                .button("批量删除")
                .outline()
                .small()
                .disabled(!ready || count == 0)
                .clicked()
            {
                catalog.confirm_batch_delete = true;
            }
            if ui
                .button("退出批量")
                .ghost()
                .small()
                .disabled(!ready)
                .clicked()
            {
                catalog.marked.clear();
                catalog.batch_mode = false;
            }
        }
    });
    if catalog.confirm_batch_delete {
        ui.text(format!("确定删除选中的 {count} 项收藏？删除后无法恢复。"))
            .text_sm()
            .text_color(danger)
            .w_fill();
        return;
    }
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        let mut target = catalog.move_group;
        let mut choices = vec![(None, "选择目标分组")];
        choices.extend(
            catalog
                .group_choices()
                .into_iter()
                .filter(|(id, _)| catalog.known_group(*id))
                .map(|(id, name)| (Some(id), name)),
        );
        ui.select(&mut target, &choices)
            .w_fill()
            .disabled(!ready)
            .aria_label("批量移动目标分组");
        catalog.move_group = target;
        if !catalog.groups_loaded {
            groups::read_button(ui, ready, actions);
        }
        if ui
            .button("移动所选")
            .outline()
            .small()
            .disabled(!ready || count == 0 || target.is_none())
            .clicked()
        {
            let batch = Batch::new(catalog.marked.iter().cloned(), target);
            actions.push(Action::Query(Query::FavoriteWrite(FavoriteWrite::Batch(
                batch,
            ))));
        }
    });
    if let Some(error) = &catalog.group_error {
        ui.text(error)
            .text_sm()
            .text_color(danger)
            .line_clamp(1)
            .w_fill()
            .tooltip(error);
    }
}

fn favorite_row(ui: &mut Ui<'_>, item: &Favorite, selected: bool, ready: bool) -> bool {
    let theme = ui.theme();
    let title = item.summary_text().trim();
    let author = item.author_text();
    let date = super::super::browse::favorites::time(item)
        .and_then(|millis| i64::try_from(millis).ok())
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|date| {
            date.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        });
    let starred = item.star_mark == Some(true);
    let star = if starred { "★ " } else { "" };
    let label = format!("{star}[{}] {title}", item.kind_text());
    let row = ui
        .row()
        .w_fill()
        .p(8)
        .gap(10)
        .items_center()
        .rounded(8)
        .border(
            1,
            if selected {
                theme.accent.alpha(0.45)
            } else {
                theme.border
            },
        );
    let row = if selected {
        row.bg(theme.accent.alpha(0.10))
    } else {
        row
    };
    let row = if ready {
        row.hover(|style| style.bg(theme.accent.alpha(0.14)))
    } else {
        row
    };
    row.children(|ui| {
        type_icon(ui, item);
        ui.column().w_fill().gap(3).children(|ui| {
            ui.text(title).font_medium().truncate().w_fill();
            if let Some(brief) = secondary_summary(item) {
                ui.text(brief).text_sm().muted().truncate().w_fill();
            }
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.badge(item.kind_text());
                if starred {
                    ui.icon(IconName::Star).size(13).text_color(theme.accent);
                }
                if !author.is_empty() {
                    ui.text(&author).text_sm().muted().truncate().w_fill();
                }
                if let Some(date) = date {
                    ui.text(date).text_sm().muted();
                }
            });
        });
        ui.icon(IconName::ChevronRight)
            .size(16)
            .text_color(theme.muted_foreground);
        // 透明按钮覆盖整行，保留键盘焦点与无障碍名称。
        ui.button("")
            .link()
            .absolute()
            .inset(0)
            .aria_label(&label)
            .tooltip(&label)
            .disabled(!ready)
            .clicked()
    })
}

pub fn secondary_summary(item: &Favorite) -> Option<&str> {
    let path = match item.kind {
        Some(2) => "/link_summary/brief",
        Some(8) => "/rich_media_summary/brief",
        _ => return None,
    };
    item.summary
        .pointer(path)?
        .as_str()
        .map(str::trim)
        .filter(|brief| !brief.is_empty() && *brief != item.summary_text().trim())
}

pub fn type_icon(ui: &mut Ui<'_>, item: &Favorite) {
    let theme = ui.theme();
    let icon = match item.display_kind() {
        Some(1) => IconName::FileText,
        Some(2) => IconName::Link,
        Some(3) => IconName::Image,
        Some(4 | 9) => IconName::Mic,
        Some(5) => IconName::Video,
        Some(6) => IconName::File,
        Some(7) => IconName::MapPin,
        Some(8) => IconName::Code,
        _ => IconName::Bookmark,
    };
    ui.row()
        .size(36, 36)
        .center()
        .rounded(8)
        .bg(theme.accent.alpha(0.12))
        .children(|ui| {
            ui.icon(icon).size(19).text_color(theme.accent);
        });
}

pub fn empty(ui: &mut Ui<'_>, icon: IconName, title: &str, hint: &str) {
    let theme = ui.theme();
    ui.column().fill().center().p(16).gap(6).children(|ui| {
        ui.icon(icon).size(28).text_color(theme.muted_foreground);
        ui.text(title)
            .font_semibold()
            .text_align(cpui::Align::Center)
            .w_fill();
        ui.text(hint)
            .text_sm()
            .muted()
            .text_align(cpui::Align::Center)
            .w_fill();
    });
}
