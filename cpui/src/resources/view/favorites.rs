//! QQ 收藏 tab：工具条、条目列表与只读正文。

use crate::resources::browse::{Detail, Owner, Query};
use crate::resources::{Action, Resources, owner_label};
use cpui::Ui;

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
    if let Some(label) = owner_label(owner, accounts) {
        ui.text(format!("查询账号：{label}")).text_sm().muted();
    }
    if let Some(error) = &resources.browse.error {
        ui.text(error).text_sm().text_color(theme.danger);
    }
    if let Some(note) = resources.browse.note {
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

fn list(ui: &mut Ui<'_>, resources: &mut Resources, ready: bool, actions: &mut Vec<Action>) {
    ui.scroll().fill().gap(4).children(|ui| {
        if resources.browse.favorites.is_empty() {
            ui.text("没有可显示的收藏；点上方按钮获取列表。")
                .text_sm()
                .muted();
            return;
        }
        for item in &resources.browse.favorites {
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
