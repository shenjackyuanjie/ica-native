//! QQ 收藏 tab：检索、类型筛选、工具条、新建与删除、条目列表与只读正文。

use crate::features::resources::browse::{
    BRIEF_MAX, DraftKind, FavoriteDraft, FavoriteFilter, Owner, Query, TITLE_MAX,
};
use crate::features::resources::{Action, Resources, owner_label};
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

/// 新建收藏可选的类型，与 Electron 编辑器一致。
const DRAFT_KINDS: [DraftKind; 3] = [DraftKind::Text, DraftKind::Link, DraftKind::Rich];

pub fn show(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    owner: Option<Owner>,
    accounts: &[(usize, String)],
    online: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    let busy = resources.favorites.pending();
    let working = resources.favorites.mutating();
    // 读查询或写操作在途时锁住会改列表的动作，避免旧游标与乐观摘除互相覆盖。
    let ready = online && owner.is_some() && !busy && !working;
    toolbar(ui, resources, ready, busy, working, actions);
    search(ui, resources);
    if let Some(label) = owner_label(owner, accounts) {
        ui.text(format!("查询账号：{label}")).text_sm().muted();
    }
    if let Some(error) = &resources.favorites.error {
        ui.text(error).text_sm().text_color(theme.danger);
    }
    if let Some(note) = &resources.favorites.note {
        ui.text(note).text_sm().muted();
    }
    if resources.favorites.composing {
        composer(ui, resources, ready, working, actions);
    }
    list(ui, resources, ready, actions);
    detail_view(ui, resources, ready, actions);
}

fn toolbar(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    ready: bool,
    busy: bool,
    working: bool,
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
        if resources.favorites.has_more
            && ui
                .button("加载更多")
                .outline()
                .small()
                .disabled(!ready)
                .clicked()
        {
            actions.push(Action::Query(Query::Favorites(
                resources.favorites.next_offset,
            )));
        }
        if ui
            .button("新建收藏")
            .primary()
            .small()
            .disabled(!ready || resources.favorites.composing)
            .clicked()
        {
            resources.favorites.open_composer();
        }
        if !resources.favorites.favorites.is_empty() {
            ui.text(format!("已列出 {} 条", resources.favorites.favorites.len()))
                .text_sm()
                .muted();
        }
        ui.spacer();
        if busy {
            ui.text("查询中…").text_sm().muted();
        } else if working {
            ui.text("正在提交…").text_sm().muted();
        }
    });
}

/// 关键词与类型筛选只作用于已加载条目，不触发新请求、也不影响分页游标。
fn search(ui: &mut Ui<'_>, resources: &mut Resources) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text_input(&mut resources.favorites.query)
            .placeholder("搜索标题、摘要或发送者")
            .aria_label("搜索收藏")
            .max_length(120)
            .w_fill();
        ui.text(format!("命中 {}", resources.favorites.visible_count()))
            .text_sm()
            .muted();
    });
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        for filter in FILTERS {
            let active = resources.favorites.filter == filter;
            let button = ui.button(filter.label()).small();
            let button = if active {
                button.primary()
            } else {
                button.ghost()
            };
            if button.clicked() {
                resources.favorites.filter = filter;
            }
        }
        ui.spacer();
    });
}

/// 新建收藏表单：字段随类型切换，校验失败或 Bridge 拒绝时保留草稿并就地显示原因。
/// 提交期间整张表单冻结（输入、类型与取消都禁用），避免回执落地时覆盖用户刚写的内容。
fn composer(
    ui: &mut Ui<'_>,
    resources: &mut Resources,
    ready: bool,
    working: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    ui.column()
        .w_fill()
        .p(8)
        .gap(6)
        .rounded(8)
        .bg(theme.muted)
        .children(|ui| {
            ui.text("新建收藏").font_medium();
            if working {
                ui.text(format!(
                    "类型：{}（正在提交）",
                    resources.favorites.draft.kind.label()
                ))
                .text_sm()
                .muted();
            } else {
                let _ = ui
                    .segmented(&mut resources.favorites.draft.kind)
                    .small()
                    .aria_label("收藏类型")
                    .children(|group| {
                        for kind in DRAFT_KINDS {
                            group.item(kind, kind.label());
                        }
                    });
            }
            let draft = &mut resources.favorites.draft;
            match draft.kind {
                DraftKind::Text => {
                    ui.textarea(&mut draft.text)
                        .placeholder("记录想留住的内容…")
                        .aria_label("收藏正文")
                        .disabled(working)
                        .h(96)
                        .w_fill();
                }
                DraftKind::Link => {
                    ui.text_input(&mut draft.url)
                        .placeholder("https://")
                        .aria_label("链接地址")
                        .max_length(2048)
                        .disabled(working)
                        .w_fill();
                    title_brief(ui, draft, working);
                }
                DraftKind::Rich => {
                    ui.textarea(&mut draft.html)
                        .placeholder("<p>笔记正文</p>")
                        .aria_label("HTML 正文")
                        .mono()
                        .disabled(working)
                        .h(96)
                        .w_fill();
                    title_brief(ui, draft, working);
                }
            }
            if let Some(error) = &resources.favorites.form_error {
                ui.text(error).text_sm().text_color(theme.danger);
            }
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text("创建后自动刷新列表；HTML 只按源码保存，不在客户端渲染。")
                    .text_sm()
                    .muted()
                    .truncate();
                ui.spacer();
                if ui
                    .button("取消")
                    .ghost()
                    .small()
                    .disabled(working)
                    .clicked()
                {
                    resources.favorites.discard_draft();
                }
                if ui
                    .button("创建收藏")
                    .primary()
                    .small()
                    .disabled(!ready)
                    .clicked()
                {
                    actions.push(Action::FavoriteAdd);
                }
            });
        });
}

fn title_brief(ui: &mut Ui<'_>, draft: &mut FavoriteDraft, working: bool) {
    ui.text_input(&mut draft.title)
        .placeholder("给这条收藏起个名字")
        .aria_label("收藏标题")
        .max_length(TITLE_MAX)
        .disabled(working)
        .w_fill();
    ui.text_input(&mut draft.brief)
        .placeholder("摘要（选填），方便在列表中查找")
        .aria_label("收藏摘要")
        .max_length(BRIEF_MAX)
        .disabled(working)
        .w_fill();
}

fn list(ui: &mut Ui<'_>, resources: &mut Resources, ready: bool, actions: &mut Vec<Action>) {
    let total = resources.favorites.favorites.len();
    let matched = resources.favorites.visible_count();
    ui.scroll().fill().gap(4).children(|ui| {
        if total == 0 {
            ui.text("没有可显示的收藏；点上方按钮获取列表。")
                .text_sm()
                .muted();
            return;
        }
        if matched == 0 {
            let hint = if resources.favorites.filtering() {
                format!("没有匹配的收藏（已加载 {total} 条）；换个关键词或类型试试。")
            } else {
                format!("没有可显示的收藏（已加载 {total} 条）。")
            };
            ui.text(hint).text_sm().muted();
            return;
        }
        for item in resources.favorites.visible() {
            let star = if item.star_mark == Some(true) {
                "★ "
            } else {
                ""
            };
            let label = format!("{star}[{}] {}", item.kind_text(), item.summary_text());
            let selected = resources.favorites.selected.as_deref() == Some(item.cid.as_str());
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

/// 详情与删除确认。删除前必须在这里二次确认；确认后由 `Action::FavoriteDelete` 提交。
fn detail_view(ui: &mut Ui<'_>, resources: &mut Resources, ready: bool, actions: &mut Vec<Action>) {
    let theme = ui.theme();
    let Some(detail) = resources.favorites.detail.as_ref() else {
        return;
    };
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
            if let Some(text) = detail.text() {
                ui.scroll().h(140).fill().children(|ui| {
                    ui.text(text).text_sm().selectable();
                });
                if ui.button("复制正文").ghost().small().clicked() {
                    ui.copy_text(text);
                    ui.toast("已复制正文");
                }
            } else if let Some(html) = detail.html_source() {
                ui.text("HTML 笔记源码（仅按纯文本显示，不渲染也不执行其中的内容）")
                    .text_sm()
                    .muted();
                ui.scroll().h(140).fill().children(|ui| {
                    ui.text(html).text_sm().mono().selectable();
                });
                if ui.button("复制源码").ghost().small().clicked() {
                    ui.copy_text(html);
                    ui.toast("已复制源码");
                }
            } else {
                ui.text("此条目没有可显示的纯文本正文；不会打开外链或下载附件。")
                    .text_sm()
                    .muted();
            }
        });
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if resources.favorites.confirm_delete {
            ui.text("确认删除这条收藏？删除后无法恢复。")
                .text_sm()
                .text_color(theme.danger);
            ui.spacer();
            if ui
                .button("确认删除")
                .danger()
                .small()
                .disabled(!ready)
                .clicked()
            {
                actions.push(Action::FavoriteDelete);
            }
            if ui.button("取消").ghost().small().clicked() {
                resources.favorites.confirm_delete = false;
            }
        } else {
            if ui
                .button("删除这条收藏")
                .outline()
                .small()
                .disabled(!ready)
                .clicked()
            {
                resources.favorites.confirm_delete = true;
            }
            ui.spacer();
        }
    });
}
