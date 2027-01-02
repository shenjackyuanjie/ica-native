//! 检索窗口工具条：关键词、检索模式、日期与发言人筛选。

use crate::chat::lookup::archive::{self, RoomFilter, SenderScope};
use crate::chat::lookup::view::Action;
use crate::chat::lookup::{Lookup, Tab};
use cpui::{IconName, Ui};

fn room_filter(ui: &mut Ui<'_>, filter: &mut RoomFilter) -> bool {
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        ui.text("会话类型").text_sm().muted();
        ui.segmented(filter)
            .aria_label("会话类型")
            .small()
            .w_fill()
            .children(|g| {
                g.item(RoomFilter::All, "全部");
                g.item(RoomFilter::Private, "仅私聊");
                g.item(RoomFilter::Group, "仅群聊");
            })
    })
}

pub fn toolbar(ui: &mut Ui<'_>, state: &mut Lookup) -> Option<Action> {
    let mut submit = false;
    let mut stop = false;
    let tab = state.tab;
    let mut running = match tab {
        Tab::Room => state.archive.running(),
        Tab::Global => state.global.running(),
        Tab::Sender => state.sender.running(),
        Tab::Roam => false,
    };
    let t = ui.theme();
    ui.column()
        .w_fill()
        .px(16)
        .py(14)
        .gap(10)
        .bg(t.surface)
        .children(|ui| {
            if tab != Tab::Roam {
                ui.key(("query", tab), |ui| {
                    ui.row().w_fill().items_center().gap(10).children(|ui| {
                        let (query, hint, label) = match tab {
                            Tab::Room => (
                                &mut state.archive.form.keyword,
                                "搜索消息或文件名",
                                "会话检索关键词",
                            ),
                            Tab::Global => (
                                &mut state.global.form.keyword,
                                "搜索当前账号的聊天记录",
                                "全局检索关键词",
                            ),
                            Tab::Sender => (
                                &mut state.sender_filter.query,
                                "搜索发言人昵称或 QQ 号",
                                "发言人",
                            ),
                            Tab::Roam => unreachable!(),
                        };
                        let input = ui
                            .text_input(query)
                            .icon(IconName::Search)
                            .placeholder(hint)
                            .aria_label(label)
                            .clearable()
                            .w_fill()
                            .h(38)
                            .response();
                        if std::mem::take(&mut state.focus_tools) {
                            ui.focus(&input);
                        }
                        if input.changed() && query.is_empty() && !running {
                            if tab == Tab::Room
                                && state.archive.form.start.is_empty()
                                && state.archive.form.end.is_empty()
                            {
                                state.archive = archive::Archive::default();
                                state.reset_results = true;
                            } else if tab == Tab::Global
                                && state.global.form.start.is_empty()
                                && state.global.form.end.is_empty()
                            {
                                state.global.reset_results();
                                state.reset_results = true;
                            }
                        }
                        if input.changed() && tab == Tab::Sender {
                            state.sender_filter.selected_id = None;
                            state.sender_filter.selected_name.clear();
                            state.picking_sender = true;
                        }
                        submit = input.submitted();
                        if running && tab != Tab::Room {
                            stop = ui.button("停止").outline().clicked();
                        } else {
                            submit |= ui.button("搜索").primary().disabled(running).clicked();
                        }
                    });
                });
            }
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                if ui
                    .segmented(&mut state.tab)
                    .w_fill()
                    .aria_label("检索模式")
                    .children(|g| {
                        g.item(Tab::Room, "本会话");
                        g.item(Tab::Global, "全局");
                        g.item(Tab::Sender, "发言人");
                        g.item(Tab::Roam, "漫游");
                    })
                {
                    state.focus_tools = true;
                    ui.request_repaint();
                }
                if tab != Tab::Roam
                    && ui
                        .button("日期")
                        .icon(IconName::Calendar)
                        .ghost()
                        .tooltip("按起止日期筛选")
                        .clicked()
                {
                    state.dates_open = !state.dates_open;
                }
            });
            if tab != state.tab || tab == Tab::Roam {
                return;
            }
            let cross_room = match tab {
                Tab::Global => Some(&mut state.global),
                Tab::Sender if state.sender_filter.scope == SenderScope::AllRooms => {
                    Some(&mut state.sender)
                }
                _ => None,
            };
            if let Some(search) = cross_room
                && room_filter(ui, &mut search.form.room_filter)
            {
                search.reset_results();
                state.reset_results = true;
                submit = if tab == Tab::Global {
                    let form = &search.form;
                    !form.keyword.trim().is_empty()
                        || !form.start.is_empty()
                        || !form.end.is_empty()
                } else {
                    !state.sender_filter.query.trim().is_empty()
                };
                running = false;
            }
            let (start, end) = match tab {
                Tab::Room => (&mut state.archive.form.start, &mut state.archive.form.end),
                Tab::Global => (&mut state.global.form.start, &mut state.global.form.end),
                Tab::Sender => (&mut state.sender.form.start, &mut state.sender.form.end),
                Tab::Roam => unreachable!(),
            };
            if state.dates_open {
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    submit |= ui
                        .text_input(start)
                        .aria_label("起始日期")
                        .placeholder("起始 YYYY-MM-DD")
                        .w_fill()
                        .response()
                        .submitted();
                    ui.text("至").muted().text_sm();
                    submit |= ui
                        .text_input(end)
                        .aria_label("结束日期")
                        .placeholder("结束 YYYY-MM-DD")
                        .w_fill()
                        .response()
                        .submitted();
                    if ui
                        .button("清空日期")
                        .icon(IconName::Close)
                        .icon_only()
                        .ghost()
                        .small()
                        .tooltip("清空日期")
                        .clicked()
                    {
                        start.clear();
                        end.clear();
                    }
                });
            } else if !start.is_empty() || !end.is_empty() {
                let caption = format!(
                    "{} 至 {}",
                    if start.is_empty() { "最早" } else { start },
                    if end.is_empty() { "今天" } else { end }
                );
                if ui
                    .button(caption)
                    .icon(IconName::CalendarCheck)
                    .small()
                    .ghost()
                    .clicked()
                {
                    state.dates_open = true;
                }
            }
            if tab == Tab::Sender {
                let s = &mut state.sender_filter;
                submit |= ui
                    .text_input(&mut state.sender.form.keyword)
                    .placeholder("可选：按消息关键词筛选")
                    .aria_label("发言内容关键词")
                    .clearable()
                    .w_fill()
                    .response()
                    .submitted();
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    if !running {
                        if ui
                            .segmented(&mut s.scope)
                            .small()
                            .aria_label("发言人范围")
                            .children(|g| {
                                g.item(SenderScope::CurrentRoom, "本会话");
                                g.item(SenderScope::AllRooms, "全部会话");
                            })
                        {
                            state.sender.reset_results();
                            state.picking_sender = true;
                            submit = !s.query.trim().is_empty();
                        }
                        if state.sender.started()
                            && !state.picking_sender
                            && ui
                                .button("换人")
                                .ghost()
                                .small()
                                .icon(IconName::Users)
                                .clicked()
                        {
                            state.picking_sender = true;
                            state.focus_tools = true;
                            s.query.clear();
                            s.selected_name.clear();
                            s.selected_id = None;
                        }
                    }
                    ui.text(&s.selected_name)
                        .text_sm()
                        .muted()
                        .truncate()
                        .w_fill();
                });
            }
        });
    if stop {
        Some(Action::Stop)
    } else if submit && !running && state.tab == tab {
        Some(Action::Search)
    } else {
        None
    }
}
