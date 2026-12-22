//! 收藏详情及编辑器：正文只读、删除二次确认与按类型编辑草稿。

use super::{empty, secondary_summary, type_icon};
use crate::features::resources::Action;
use crate::features::resources::browse::{
    BRIEF_MAX, Browser, Detail, DraftKind, FavoriteDraft, TITLE_MAX,
};
use cpui::{IconName, Ui};

const DRAFT_KINDS: [DraftKind; 3] = [DraftKind::Text, DraftKind::Link, DraftKind::Rich];

pub fn show(
    ui: &mut Ui<'_>,
    browse: &mut Browser,
    ready: bool,
    compact: bool,
    actions: &mut Vec<Action>,
) {
    let theme = ui.theme();
    ui.column()
        .fill()
        .rounded(10)
        .bg(theme.surface)
        .border(1, theme.border)
        .children(|ui| {
            if browse.composing {
                composer(ui, browse, ready, actions);
            } else if browse.detail.is_some() {
                let back = heading(ui, "收藏详情", compact);
                if back {
                    browse.selected = None;
                    browse.detail = None;
                    browse.confirm_delete = false;
                    return;
                }
                if let Some(detail) = &browse.detail {
                    ui.key((&detail.collection.cid, "detail"), |ui| {
                        detail_body(ui, detail);
                    });
                }
                delete_footer(ui, browse, ready, actions);
            } else {
                heading(ui, "收藏详情", false);
                empty(
                    ui,
                    IconName::FileText,
                    "还未选择收藏",
                    "选中列表中的条目，即可在这里查看详情。",
                );
            }
        });
}

fn heading(ui: &mut Ui<'_>, title: &str, back_button: bool) -> bool {
    let border = ui.theme().border;
    let back = ui
        .row()
        .w_fill()
        .p(12)
        .gap(8)
        .items_center()
        .children(|ui| {
            ui.text(title).font_semibold().w_fill().truncate();
            back_button
                && ui
                    .button("返回列表")
                    .icon(IconName::ArrowLeft)
                    .ghost()
                    .small()
                    .clicked()
        });
    ui.row().w_fill().h(1).bg(border);
    back
}

fn detail_body(ui: &mut Ui<'_>, detail: &Detail) {
    let theme = ui.theme();
    let item = &detail.collection;
    ui.scroll()
        .fill()
        .p(12)
        .gap(12)
        .scrollbar_gutter()
        .children(|ui| {
            ui.row().w_fill().gap(10).items_start().children(|ui| {
                type_icon(ui, item);
                ui.column().w_fill().gap(5).children(|ui| {
                    ui.text(item.summary_text().trim())
                        .font_semibold()
                        .w_fill()
                        .selectable();
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.badge(item.kind_text());
                        if item.star_mark == Some(true) {
                            ui.badge("已标星").primary();
                        }
                    });
                    let author = item.author_text();
                    if !author.is_empty() {
                        ui.text(format!("来源：{author}"))
                            .text_sm()
                            .muted()
                            .w_fill()
                            .selectable();
                    }
                    if let Some(brief) = secondary_summary(item) {
                        ui.text(brief).text_sm().muted().w_fill().selectable();
                    }
                });
            });
            let body = detail
                .text()
                .map(|text| (text, false))
                .or_else(|| detail.html_source().map(|html| (html, true)));
            if let Some((text, source)) = body {
                let (title, copy) = if source {
                    ("HTML 笔记源码", "复制源码")
                } else {
                    ("正文", "复制正文")
                };
                ui.column()
                    .w_fill()
                    .p(10)
                    .gap(6)
                    .rounded(8)
                    .bg(theme.muted)
                    .children(|ui| {
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(title).text_sm().font_medium().w_fill();
                            if ui
                                .button(copy)
                                .icon(IconName::Copy)
                                .ghost()
                                .small()
                                .clicked()
                            {
                                ui.copy_text(text);
                                ui.toast(if source {
                                    "已复制源码"
                                } else {
                                    "已复制正文"
                                });
                            }
                        });
                        if source {
                            ui.text("以纯文本显示源码，不渲染 HTML。").text_sm().muted();
                            ui.text(text).text_sm().mono().w_fill().selectable();
                        } else {
                            ui.text(text).text_sm().w_fill().selectable();
                        }
                    });
            } else {
                ui.text("此条目没有可显示的纯文本正文。收藏详情不会打开外链或下载附件。")
                    .text_sm()
                    .muted()
                    .w_fill();
            }
        });
}

fn delete_footer(ui: &mut Ui<'_>, browse: &mut Browser, ready: bool, actions: &mut Vec<Action>) {
    let theme = ui.theme();
    ui.row().w_fill().h(1).bg(theme.border);
    ui.column().w_fill().p(10).gap(6).children(|ui| {
        if browse.confirm_delete {
            ui.text("确认删除这条收藏？删除后无法恢复。")
                .text_sm()
                .text_color(theme.danger)
                .w_fill();
        }
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.spacer();
            if browse.confirm_delete {
                if ui.button("取消").ghost().small().clicked() {
                    browse.confirm_delete = false;
                }
                if ui
                    .button("确认删除")
                    .danger()
                    .small()
                    .disabled(!ready)
                    .clicked()
                {
                    actions.push(Action::FavoriteDelete);
                }
            } else if ui
                .button("删除这条收藏")
                .icon(IconName::Trash)
                .outline()
                .small()
                .disabled(!ready)
                .clicked()
            {
                browse.confirm_delete = true;
            }
        });
    });
}

fn composer(ui: &mut Ui<'_>, browse: &mut Browser, ready: bool, actions: &mut Vec<Action>) {
    let theme = ui.theme();
    let working = browse.mutating();
    heading(ui, "新建收藏", false);
    ui.scroll()
        .fill()
        .p(12)
        .gap(8)
        .scrollbar_gutter()
        .children(|ui| {
            // 写操作在途时冻结输入、类型和取消；失败时原草稿与错误留在此处。
            if working {
                ui.text(format!("类型：{}（正在提交）", browse.draft.kind.label()))
                    .text_sm()
                    .muted();
            } else {
                ui.segmented(&mut browse.draft.kind)
                    .small()
                    .w_fill()
                    .aria_label("收藏类型")
                    .children(|group| {
                        for kind in DRAFT_KINDS {
                            group.item(kind, kind.label());
                        }
                    });
            }
            let draft = &mut browse.draft;
            match draft.kind {
                DraftKind::Text => {
                    ui.text("正文").text_sm().font_medium();
                    ui.textarea(&mut draft.text)
                        .placeholder("记录想留住的内容…")
                        .aria_label("收藏正文")
                        .disabled(working)
                        .h(120)
                        .w_fill();
                }
                DraftKind::Link => {
                    ui.text("链接地址").text_sm().font_medium();
                    ui.text_input(&mut draft.url)
                        .icon(IconName::Link)
                        .placeholder("https://")
                        .aria_label("链接地址")
                        .max_length(2048)
                        .disabled(working)
                        .w_fill();
                    title_brief(ui, draft, working);
                }
                DraftKind::Rich => {
                    title_brief(ui, draft, working);
                    ui.text("HTML 正文").text_sm().font_medium();
                    ui.textarea(&mut draft.html)
                        .placeholder("<p>笔记正文</p>")
                        .aria_label("HTML 正文")
                        .mono()
                        .disabled(working)
                        .h(128)
                        .w_fill();
                    ui.text("只保存 HTML 源码，不渲染预览。").text_sm().muted();
                }
            }
        });
    ui.row().w_fill().h(1).bg(theme.border);
    ui.column().w_fill().p(10).gap(6).children(|ui| {
        if let Some(error) = &browse.form_error {
            ui.text(error)
                .text_sm()
                .text_color(theme.danger)
                .line_clamp(2)
                .w_fill()
                .tooltip(error);
        }
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("创建后自动刷新列表。")
                .text_sm()
                .muted()
                .w_fill()
                .truncate();
            if ui
                .button("取消")
                .ghost()
                .small()
                .disabled(working)
                .clicked()
            {
                browse.discard_draft();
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
    ui.text("标题").text_sm().font_medium();
    ui.text_input(&mut draft.title)
        .placeholder("给这条收藏起个名字")
        .aria_label("收藏标题")
        .max_length(TITLE_MAX)
        .disabled(working)
        .w_fill();
    ui.text("摘要（选填）").text_sm().font_medium();
    ui.text_input(&mut draft.brief)
        .placeholder("方便在列表中查找")
        .aria_label("收藏摘要")
        .max_length(BRIEF_MAX)
        .disabled(working)
        .w_fill();
}
