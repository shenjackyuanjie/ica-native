//! QQ 收藏 tab：检索、类型筛选、工具条、条目列表与只读正文。

use crate::resources::browse::{Detail, FavoriteFilter, Owner, Query};
use crate::resources::{Action, Resources, owner_label};
use cpui::Ui;

/// 类型筛选的展示顺序。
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
    let theme = ui.theme();
    let busy = resources.browse.pending();
    let ready = online && owner.is_some() && !busy;
    toolbar(ui, resources, ready, busy, actions);
    search(ui, resources);
    if let Some(label) = owner_label(owner, accounts) {
        ui.text(format!("查询账号：{label}")).text_sm().muted();
    }
    if let Some(error) = &resources.browse.error {
        ui.text(error).text_sm().text_color(theme.danger);
    }
    if let Some(note) = &resources.browse.note {
        ui.text(note).text_sm().muted();
    }
    list(ui, resources, ready, actions);
    if let Some(detail) = &resources.browse.detail {
        detail_view(ui, detail);
    }
}

fn toolbar(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    ready: bool,
    busy: bool,
    actions: &mut Vec<Action>,
) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if ui
            .button("读取／刷新收藏")
            .outline()
            .small()
            .disabled(!ready)
            .clicked()
        {
            actions.push(Action::Query(Query::Favorites(0)));
        }
        if resources.browse.has_more
            && ui
                .button("加载更多")
                .outline()
                .small()
                .disabled(!ready)
                .clicked()
        {
            actions.push(Action::Query(Query::Favorites(
                resources.browse.next_offset,
            )));
        }
        if !resources.browse.favorites.is_empty() {
            ui.text(format!("已列出 {} 条", resources.browse.favorites.len()))
                .text_sm()
                .muted();
        }
        ui.spacer();
        if busy {
            ui.text("查询中…").text_sm().muted();
        }
    });
}

/// 关键词与类型筛选只作用于已加载条目，不触发新请求、也不影响分页游标。
fn search(ui: &mut Ui<'_>, resources: &mut Resources) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text_input(&mut resources.browse.query)
            .placeholder("搜索标题、摘要或发送者")
            .aria_label("搜索收藏")
            .max_length(120)
            .w_fill();
        ui.text(format!("命中 {}", resources.browse.visible_count()))
            .text_sm()
            .muted();
    });
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        for filter in FILTERS {
            let active = resources.browse.filter == filter;
            let button = ui.button(filter.label()).small();
            let button = if active {
                button.primary()
            } else {
                button.ghost()
            };
            if button.clicked() {
                resources.browse.filter = filter;
            }
        }
        ui.spacer();
    });
}

fn list(ui: &mut Ui<'_>, resources: &mut Resources, ready: bool, actions: &mut Vec<Action>) {
    let total = resources.browse.favorites.len();
    let matched = resources.browse.visible_count();
    ui.scroll().fill().gap(4).children(|ui| {
        if total == 0 {
            ui.text("没有可显示的收藏；点上方按钮获取列表。")
                .text_sm()
                .muted();
            return;
        }
        if matched == 0 {
            let hint = if resources.browse.filtering() {
                format!("没有匹配的收藏（已加载 {total} 条）；换个关键词或类型试试。")
            } else {
                format!("没有可显示的收藏（已加载 {total} 条）。")
            };
            ui.text(hint).text_sm().muted();
            return;
        }
        for item in resources.browse.visible() {
            let star = if item.star_mark == Some(true) {
                "★ "
            } else {
                ""
            };
            let label = format!("{star}[{}] {}", item.kind_text(), item.summary_text());
            let selected = resources.browse.selected.as_deref() == Some(item.cid.as_str());
            let button = ui.button(label).small().w_fill().disabled(!ready);
            let button = if selected {
                button.primary()
            } else {
                button.outline()
            };
            if button.clicked() {
                actions.push(Action::Query(Query::Detail(item.cid.clone())));
            }
        }
    });
}

fn detail_view(ui: &mut Ui<'_>, detail: &Detail) {
    let theme = ui.theme();
    ui.column()
        .w_fill()
        .p(8)
        .gap(4)
        .rounded(8)
        .bg(theme.muted)
        .children(|ui| {
            ui.text(format!(
                "{} · {}",
                detail.collection.kind_text(),
                detail.collection.summary_text()
            ))
            .font_medium()
            .truncate();
            match detail.text() {
                Some(text) => {
                    ui.scroll().h(140).fill().children(|ui| {
                        ui.text(text).text_sm().selectable();
                    });
                    if ui.button("复制正文").ghost().small().clicked() {
                        ui.copy_text(text);
                        ui.toast("已复制正文");
                    }
                }
                None => {
                    ui.text("此条目没有可显示的纯文本正文；不会打开外链或下载附件。")
                        .text_sm()
                        .muted();
                }
            }
        });
}
