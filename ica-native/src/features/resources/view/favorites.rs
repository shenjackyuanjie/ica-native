//! QQ 收藏工作区：账户工具栏、筛选与分页列表，以及独立的新建／详情区域。

mod inspector;

#[cfg(test)]
mod tests;

use crate::features::resources::browse::{Browser, Favorite, FavoriteFilter, Owner, Query};
use crate::features::resources::{Action, Resources, owner_label};
use cpui::{IconName, Ui};

const FILTERS: [FavoriteFilter; 6] = [
    FavoriteFilter::All,
    FavoriteFilter::Text,
    FavoriteFilter::Image,
    FavoriteFilter::Audio,
    FavoriteFilter::Video,
    FavoriteFilter::File,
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
    // 读写在途时锁住列表动作，避免旧游标与乐观摘除互相覆盖。
    let ready = online && owner.is_some() && !browse.pending() && !browse.mutating();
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
            if wide {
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
                    .button("新建收藏")
                    .icon(IconName::Plus)
                    .primary()
                    .small()
                    .disabled(!ready || browse.composing)
                    .clicked()
                {
                    browse.open_composer();
                }
            });
            let status = if !online {
                Some("未连接")
            } else if browse.pending() {
                Some("查询中…")
            } else if browse.mutating() {
                Some("正在提交…")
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
    ui.column()
        .fill()
        .rounded(10)
        .bg(theme.surface)
        .border(1, theme.border)
        .children(|ui| {
            ui.column().w_fill().p(10).gap(8).children(|ui| {
                // 关键词与类型仅筛选已加载条目，不触发请求或影响分页游标。
                ui.text_input(&mut browse.query)
                    .icon(IconName::Search)
                    .clearable()
                    .placeholder("搜索已加载的收藏")
                    .aria_label("搜索收藏")
                    .max_length(120)
                    .w_fill();
                if ui.available_width() < 20.0 * theme.font_size {
                    let filters = FILTERS.map(|filter| (filter, filter.label()));
                    ui.select(&mut browse.filter, &filters)
                        .w_fill()
                        .aria_label("收藏筛选类型");
                } else {
                    ui.segmented(&mut browse.filter)
                        .small()
                        .w_fill()
                        .aria_label("收藏筛选类型")
                        .children(|group| {
                            for filter in FILTERS {
                                group.item(filter, filter.label());
                            }
                        });
                }
            });
            ui.row().w_fill().h(1).bg(theme.border);
            let total = browse.favorites.len();
            let matched = browse.visible_count();
            if matched == 0 {
                if total > 0 {
                    empty(
                        ui,
                        IconName::Search,
                        "没有匹配的收藏",
                        "搜索只检查已加载的收藏；可调整筛选或加载更多。",
                    );
                } else if browse.pending() {
                    empty(
                        ui,
                        IconName::Refresh,
                        "正在读取收藏",
                        "查询结果将在这里显示。",
                    );
                } else {
                    empty(
                        ui,
                        IconName::Bookmark,
                        "暂无可显示的收藏",
                        "连接账号后，可读取现有收藏或新建一条。",
                    );
                }
            } else {
                ui.scroll()
                    .fill()
                    .p(8)
                    .gap(4)
                    .scrollbar_gutter()
                    .children(|ui| {
                        for item in browse.visible() {
                            let selected = browse.selected.as_deref() == Some(item.cid.as_str());
                            ui.key(&item.cid, |ui| {
                                if favorite_row(ui, item, selected, ready && !browse.composing) {
                                    actions.push(Action::Query(Query::Detail(item.cid.clone())));
                                }
                            });
                        }
                    });
            }
            ui.row().w_fill().h(1).bg(theme.border);
            ui.row()
                .w_fill()
                .p(8)
                .min_h(46)
                .gap(8)
                .items_center()
                .children(|ui| {
                    let count = if browse.filtering() {
                        format!("命中 {matched} / 已加载 {total} 条")
                    } else {
                        format!("已加载 {total} 条")
                    };
                    ui.text(count).text_sm().muted().w_fill().truncate();
                    if browse.has_more
                        && ui
                            .button("加载更多")
                            .icon(IconName::ArrowDown)
                            .outline()
                            .small()
                            .disabled(!ready)
                            .clicked()
                    {
                        actions.push(Action::Query(Query::Favorites(browse.next_offset)));
                    }
                });
        });
}

fn favorite_row(ui: &mut Ui<'_>, item: &Favorite, selected: bool, ready: bool) -> bool {
    let theme = ui.theme();
    let title = item.summary_text().trim();
    let author = item.author_text();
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
    let icon = match item.kind {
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
