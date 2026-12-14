//! 每个会话一个非模态检索窗口。没有发送入口，也不依赖主窗当前选中了哪个会话。

use cpui::{IconName, Options, Theme, Ui, Window};

use crate::lookup::archive::{self, Hit, SenderScope};
use crate::lookup::{Lookup, Tab, roam};
use crate::{directory, model::Chat, windows};

pub fn show_window(ui: &mut Ui<'_>, chat: &mut Chat, key: (usize, i64)) {
    let Some(index) = chat.rooms.iter().position(|r| (r.account, r.id) == key) else {
        ui.close_window();
        return;
    };
    if ui.take_key(cpui::Key::Escape) {
        ui.close_window();
        return;
    }
    ui.set_title(format!("聊天记录 · {}", chat.rooms[index].name));
    if let Some(wait) = archive::check_timeouts(chat, index) {
        ui.request_repaint_after(wait);
    }
    if let Some(wait) = roam::tick(chat, index) {
        ui.request_repaint_after(wait);
    }
    let t = ui.theme();
    let mut jump = None;
    ui.column().fill().bg(t.background).children(|ui| {
        let state = &mut chat.rooms[index].lookup;
        let action = toolbar(ui, state);
        ui.row().w_fill().h(1).bg(t.border);
        if state.tab == Tab::Roam {
            ui.column()
                .fill()
                .p(12)
                .children(|ui| show_roam_tab(ui, chat, index));
            return;
        }
        let action = action.or(results(ui, chat, index));
        let state = &mut chat.rooms[index].lookup;
        match action {
            Some(Action::Jump(hit)) => jump = Some(hit),
            Some(Action::Members) => {
                if let Err(reason) = directory::load_members(chat, index, true) {
                    ui.toast(reason).warning();
                }
            }
            Some(Action::Stop) => match state.tab {
                Tab::Global => state.global.stop(),
                Tab::Sender => state.sender.stop(),
                _ => {}
            },
            Some(action) => {
                if let Action::Sender(id, name) = &action {
                    let form = &mut state.sender.form;
                    form.selected_id = (*id > 0).then_some(*id);
                    form.selected_name.clone_from(name);
                    form.query = if *id > 0 {
                        id.to_string()
                    } else {
                        name.clone()
                    };
                }
                let more = matches!(action, Action::More);
                if !more {
                    state.located = None;
                    state.reset_results = true;
                    state.picking_sender = false;
                }
                match state.tab {
                    Tab::Room => archive::request_room(chat, index, more),
                    Tab::Global => archive::request_global(chat, index),
                    Tab::Sender => archive::request_sender(chat, index, more),
                    Tab::Roam => unreachable!(),
                }
            }
            None => return,
        }
        ui.request_repaint();
    });
    if let Some(hit) = jump {
        let detached = windows::is_open(ui, hit.room_id);
        if let Some(target) = archive::jump_to_hit(chat, &hit, detached) {
            chat.rooms[index].lookup.located = Some((hit.room_id, hit.target));
            if detached {
                windows::open_at(ui, chat, target);
            } else {
                chat.shell.list_open = false;
                ui.open_window(Window::MAIN, Options::new("Icalingua · CPUI"));
            }
        } else {
            ui.toast("目标会话已不可用").warning();
        }
    }
}

enum Action {
    Search,
    More,
    Stop,
    Members,
    Sender(i64, String),
    Jump(Hit),
}

fn toolbar(ui: &mut Ui<'_>, state: &mut Lookup) -> Option<Action> {
    let mut submit = false;
    let mut stop = false;
    let tab = state.tab;
    let running = match tab {
        Tab::Room => state.archive.loading(),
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
                                "搜索当前账号的所有会话",
                                "全局检索关键词",
                            ),
                            Tab::Sender => (
                                &mut state.sender.form.query,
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
                                state.archive.clear_search();
                                state.reset_results = true;
                            } else if tab == Tab::Global
                                && state.global.form.start.is_empty()
                                && state.global.form.end.is_empty()
                            {
                                state.global = archive::GlobalSearch::default();
                                state.reset_results = true;
                            }
                        }
                        if input.changed() && tab == Tab::Sender {
                            state.sender.form.selected_id = None;
                            state.sender.form.selected_name.clear();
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
                let s = &mut state.sender;
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    if !running {
                        if ui
                            .segmented(&mut s.scope)
                            .small()
                            .aria_label("发言人范围")
                            .children(|g| {
                                g.item(SenderScope::CurrentRoom, "本会话");
                                g.item(SenderScope::AllRooms, "跨群");
                            })
                        {
                            state.picking_sender = true;
                            submit = !s.form.query.trim().is_empty();
                        }
                        if s.started()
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
                            s.form.query.clear();
                            s.form.selected_name.clear();
                            s.form.selected_id = None;
                        }
                    }
                    ui.text(&s.form.selected_name)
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

fn results(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) -> Option<Action> {
    let reset = std::mem::take(&mut chat.rooms[index].lookup.reset_results);
    let room = &chat.rooms[index];
    let state = &room.lookup;
    let tab = state.tab;
    let mut recent = Vec::new();
    let (hits, running, more, error, status) = match tab {
        Tab::Room => {
            let a = &state.archive;
            let label = if a.started() {
                format!("找到 {} 条记录", a.results.len())
            } else {
                recent = room
                    .messages
                    .iter()
                    .rev()
                    .filter(|m| !m.system && !m.hidden)
                    .take(50)
                    .collect::<Vec<_>>();
                format!("最近 {} 条已加载消息", recent.len())
            };
            (&a.results, a.loading(), a.more, &a.error, label)
        }
        Tab::Global => {
            let g = &state.global;
            let label = if g.started() {
                format!(
                    "{} / {} 个会话 · {} 条记录{}",
                    g.searched_rooms,
                    g.total_rooms,
                    g.results.len(),
                    if g.stopped { " · 已停止" } else { "" }
                )
            } else {
                "在当前账号的所有会话中搜索".into()
            };
            (&g.results, g.running(), false, &g.error, label)
        }
        Tab::Sender => {
            let s = &state.sender;
            if !s.running() && (!s.started() || state.picking_sender) {
                return senders(ui, chat, index);
            }
            let label = if s.scope == SenderScope::AllRooms {
                format!(
                    "{} / {} 个会话 · {} 条发言{}",
                    s.searched_rooms,
                    s.total_rooms,
                    s.results.len(),
                    if s.stopped { " · 已停止" } else { "" }
                )
            } else {
                format!("找到 {} 条发言", s.results.len())
            };
            (&s.results, s.running(), s.more, &s.error, label)
        }
        Tab::Roam => unreachable!(),
    };
    let count = hits.len() + recent.len();
    let cross =
        tab == Tab::Global || (tab == Tab::Sender && state.sender.scope == SenderScope::AllRooms);
    ui.row()
        .w_fill()
        .px(20)
        .h(36)
        .items_center()
        .gap(8)
        .children(|ui| {
            if running {
                ui.spinner();
            }
            ui.text(error.as_ref().unwrap_or(&status))
                .muted()
                .text_sm()
                .truncate()
                .w_fill();
            if count > 0 && ui.window_size().0 >= 500. {
                ui.text("点击定位到聊天").text_sm().muted();
            }
        });
    if count == 0 && !running && !more {
        let hint = match tab {
            Tab::Room if !state.archive.started() => "输入关键词或选择日期查找消息",
            Tab::Global if !state.global.started() => "输入关键词或选择日期开始搜索",
            _ => "没有匹配的消息，试试其他条件",
        };
        ui.column().fill().gap(10).center().muted().children(|ui| {
            ui.icon(IconName::Search).size(32);
            ui.text(hint);
        });
        return None;
    }
    let mut action = None;
    ui.key(("hits", tab), |ui| {
        let list = ui
            .list(count + usize::from(more && !running))
            .fill()
            .estimated_row_height(78)
            .show(|ui, i| {
                let preview = recent.get(i).map(|m| Hit::local(room, m, ""));
                let Some(hit) = preview.as_ref().or_else(|| hits.get(i)) else {
                    ui.row().w_fill().h(50).center().children(|ui| {
                        if ui.button("加载更多").outline().small().clicked() {
                            action = Some(Action::More);
                        }
                    });
                    return;
                };
                let located = state
                    .located
                    .as_ref()
                    .is_some_and(|(id, t)| *id == hit.room_id && t == &hit.target);
                if hit_row(ui, chat, hit, cross, located) {
                    action = Some(Action::Jump(hit.clone()));
                }
            });
        if reset {
            ui.set_top_row(&list, 0, 0);
        }
    });
    action
}

fn avatar(ui: &mut Ui<'_>, chat: &Chat, account: usize, id: i64, name: &str) {
    if chat.preferences.hide_avatars {
        return;
    }
    let image = (id > 0).then(|| chat.avatar(account, id, false)).flatten();
    let label = name.chars().next().unwrap_or('?').to_string();
    chat.preferences
        .reading()
        .avatar_shape
        .show(ui, &label, 0x46899D, 38., image.as_ref());
}

fn hit_row(ui: &mut Ui<'_>, chat: &Chat, hit: &Hit, cross: bool, located: bool) -> bool {
    let t = ui.theme();
    let bg = t.background;
    let (button, row) = ui
        .row()
        .w_fill()
        .mx(8)
        .px(12)
        .py(10)
        .gap(12)
        .rounded(8)
        .when(located, |r| r.bg(bg.mix(t.accent, 0.10)))
        .hover(|s| s.bg(bg.mix(t.accent, 0.07)))
        .active(|s| s.bg(bg.mix(t.accent, 0.14)))
        .children_with_response(|ui| {
            avatar(ui, chat, hit.account, hit.sender_id, &hit.author);
            ui.column().w_fill().gap(4).children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    let name = if cross {
                        format!("{} · {}", hit.author, hit.room_name)
                    } else {
                        hit.author.clone()
                    };
                    ui.text(name)
                        .font_medium()
                        .text_color(if located {
                            t.accent
                        } else {
                            t.muted_foreground
                        })
                        .text_sm()
                        .truncate()
                        .w_fill();
                    ui.text(archive::format_time(hit.time))
                        .muted()
                        .text_sm()
                        .tabular_nums(true);
                });
                let text = &hit.summary.text;
                if let Some(range) = &hit.summary.emphasis {
                    ui.rich_text::<()>(|line| {
                        line.text(&text[..range.start]);
                        line.bold(&text[range.clone()]).text_color(t.accent);
                        line.text(&text[range.end..]);
                    })
                    .w_fill()
                    .line_clamp(2);
                } else {
                    ui.text(text).w_fill().line_clamp(2);
                }
            });
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .aria_label("定位到聊天")
                .aria_description(&hit.summary.text)
                .response()
        });
    if row.hovered() {
        ui.set_cursor(cpui::CursorIcon::Pointer);
    }
    ui.tooltip(&row, "定位到聊天位置");
    button.clicked() || row.clicked()
}

fn senders(ui: &mut Ui<'_>, chat: &Chat, index: usize) -> Option<Action> {
    let room = &chat.rooms[index];
    let sender = &room.lookup.sender;
    let known = archive::known_senders(room);
    let mut people: Vec<_> = known
        .iter()
        .map(|(id, name)| (*id, name.as_str()))
        .collect();
    let members = directory::members(chat, index);
    let needle = sender.form.query.trim().to_lowercase();
    let matches = |id: i64, name: &str| {
        needle.is_empty()
            || name.to_lowercase().contains(&needle)
            || (id > 0 && id.to_string().contains(&needle))
    };
    people.retain(|(id, name)| matches(*id, name));
    let recent = people.len();
    for member in members {
        if matches(member.id, member.name())
            && !people[..recent].iter().any(|(id, _)| *id == member.id)
        {
            people.push((member.id, member.name()));
        }
    }
    let label = if people.is_empty() {
        "可直接输入 QQ 号或昵称，按回车搜索"
    } else if members.is_empty() {
        "近期发言人"
    } else {
        "近期发言人及群成员"
    };
    let mut picked = None;
    ui.row()
        .w_fill()
        .px(20)
        .h(38)
        .items_center()
        .children(|ui| {
            ui.text(sender.error.as_deref().unwrap_or(label))
                .text_sm()
                .muted()
                .truncate()
                .w_fill();
            if room.group && members.is_empty() {
                if directory::loading(chat, index) {
                    ui.spinner();
                } else if ui
                    .button("加载群成员")
                    .ghost()
                    .small()
                    .icon(IconName::Users)
                    .clicked()
                {
                    picked = Some(Action::Members);
                }
            }
        });
    let t = ui.theme();
    ui.key("people", |ui| {
        ui.list(people.len()).fill().row_height(56).show(|ui, i| {
            let (id, name) = &people[i];
            ui.row()
                .fill()
                .mx(8)
                .px(12)
                .gap(12)
                .rounded(8)
                .items_center()
                .hover(|s| s.bg(t.muted))
                .children(|ui| {
                    avatar(ui, chat, room.account, *id, name);
                    ui.text(name).w_fill().truncate();
                    if *id > 0 {
                        ui.text(id).text_sm().muted();
                    }
                    ui.icon(IconName::ChevronRight).size(16);
                    ui.with_theme(
                        Theme {
                            control_height: 56.,
                            ..t
                        },
                        |ui| {
                            if ui
                                .button("")
                                .link()
                                .absolute()
                                .inset(0)
                                .aria_label(name)
                                .aria_description("查看发言")
                                .clicked()
                            {
                                picked = Some(Action::Sender(*id, (*name).to_owned()));
                            }
                        },
                    );
                });
        })
    });
    picked
}

fn show_roam_tab(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    if !chat.rooms[index].lookup.batch.initialized {
        let limit = chat.rooms[index].lookup.batch.recent_limit;
        roam::select_recent(chat, index, limit);
    }
    let mut start_single = false;
    let mut stop_single = false;
    let mut apply_limit: Option<usize> = None;
    let mut select_all = false;
    let mut clear_all = false;
    let mut start_batch = false;
    let mut stop_batch = false;
    let host_account = chat.rooms[index].account;
    let recent = roam::recent_room_indices(chat, host_account);
    let room_summaries: Vec<(i64, String, usize)> = recent
        .iter()
        .map(|&ri| {
            let r = &chat.rooms[ri];
            (r.id, r.name.clone(), r.messages.len())
        })
        .collect();
    let cur_name = chat.rooms[index].name.clone();
    let cur_loaded = chat.rooms[index].messages.len();
    let fetching = chat.rooms[index].lookup.roam.fetching();
    let roam_status = chat.rooms[index].lookup.roam.status_text();
    let t = ui.theme();

    ui.scroll().fill().gap(10).children(|ui| {
        // C02：当前会话漫游历史
        ui.column()
            .w_fill()
            .p(10)
            .gap(8)
            .rounded(8)
            .bg(t.muted)
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.text(format!("当前会话漫游历史 · {cur_name}"))
                        .font_semibold()
                        .w_fill()
                        .truncate();
                    ui.text(format!("已加载 {cur_loaded} 条")).text_sm().muted();
                });
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if ui
                        .button("拉取漫游历史")
                        .icon(IconName::Refresh)
                        .primary()
                        .small()
                        .disabled(fetching)
                        .clicked()
                    {
                        start_single = true;
                    }
                    if ui
                        .button("停止拉取")
                        .icon(IconName::Close)
                        .outline()
                        .small()
                        .disabled(!fetching)
                        .clicked()
                    {
                        stop_single = true;
                    }
                    if fetching {
                        ui.spinner();
                    }
                });
                ui.text(&roam_status).text_sm().muted();
            });

        // C03：批量拉取近期会话历史
        let b = &mut chat.rooms[index].lookup.batch;
        let running = b.running;
        ui.column()
            .w_fill()
            .p(10)
            .gap(8)
            .rounded(8)
            .bg(t.muted)
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.text("批量拉取近期会话历史").font_semibold();
                    ui.spacer();
                    ui.text(format!("已勾选 {} 个会话", b.selected.len()))
                        .text_sm()
                        .muted();
                });
                ui.flow().w_fill().items_center().gap(6).children(|ui| {
                    ui.text("最近 N 个：").text_sm().muted();
                    let input = ui
                        .text_input(&mut b.limit_input)
                        .aria_label("近期会话数量")
                        .w(56)
                        .response();
                    if (input.submitted() || ui.button("勾选最近").outline().small().clicked())
                        && !running
                        && let Ok(n) = b.limit_input.trim().parse::<usize>()
                    {
                        apply_limit = Some(n.clamp(1, 50));
                    }
                    for preset in [3usize, 5, 10] {
                        if ui
                            .button(format!("最近{preset}个"))
                            .ghost()
                            .small()
                            .disabled(running)
                            .clicked()
                        {
                            apply_limit = Some(preset);
                        }
                    }
                    if ui
                        .button("全选")
                        .ghost()
                        .small()
                        .disabled(running)
                        .clicked()
                    {
                        select_all = true;
                    }
                    if ui
                        .button("清空")
                        .ghost()
                        .small()
                        .disabled(running)
                        .clicked()
                    {
                        clear_all = true;
                    }
                });
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if ui
                        .button("开始批量拉取")
                        .primary()
                        .small()
                        .disabled(running)
                        .clicked()
                    {
                        start_batch = true;
                    }
                    if ui
                        .button("停止批量拉取")
                        .outline()
                        .small()
                        .disabled(!running)
                        .clicked()
                    {
                        stop_batch = true;
                    }
                    if running {
                        ui.spinner();
                    }
                });
                if b.total > 0 || b.notice.is_some() {
                    let done = b.completed_count();
                    let ratio = if b.total > 0 {
                        (done as f32 / b.total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let bar_w = (ui.available_width() - 8.0).max(80.0);
                    ui.row()
                        .w(bar_w)
                        .h(6)
                        .rounded(3)
                        .bg(t.border)
                        .children(|ui| {
                            if ratio > 0.0 {
                                ui.column()
                                    .w((bar_w * ratio).max(4.0))
                                    .h(6)
                                    .rounded(3)
                                    .bg(t.accent);
                            }
                        });
                    ui.text(format!(
                        "批量进度：{done} / {} · 累计获取 {} 条{}",
                        b.total,
                        b.total_fetched(),
                        if b.stopped { "（已停止）" } else { "" }
                    ))
                    .text_sm()
                    .muted();
                    if let Some(notice) = &b.notice {
                        ui.text(notice).text_sm().muted();
                    }
                }
                for (rid, name, loaded) in &room_summaries {
                    let mut checked = b.selected.contains(rid);
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        if ui.checkbox(&mut checked, name).disabled(running).changed() {
                            if checked {
                                b.selected.insert(*rid);
                            } else {
                                b.selected.remove(rid);
                            }
                        }
                        ui.spacer();
                        ui.text(format!("已加载 {loaded} 条")).text_sm().muted();
                    });
                }
                if !b.outcomes.is_empty() {
                    ui.text("本轮结果").text_sm().font_semibold();
                    for out in &b.outcomes {
                        let detail = match &out.error {
                            Some(err) => format!("{}：失败（{err}）", out.room_name),
                            None => format!("{}：完成（+{} 条）", out.room_name, out.fetched),
                        };
                        ui.text(detail).text_sm().muted();
                    }
                }
            });
    });

    if start_single {
        roam::start_single(chat, index);
        ui.request_repaint();
    } else if stop_single {
        roam::stop_single(chat, index);
        ui.request_repaint();
    }
    if let Some(n) = apply_limit {
        roam::select_recent(chat, index, n);
    } else if select_all {
        let all: std::collections::HashSet<i64> =
            room_summaries.iter().map(|(id, _, _)| *id).collect();
        chat.rooms[index].lookup.batch.selected = all;
    } else if clear_all {
        chat.rooms[index].lookup.batch.selected.clear();
    }
    if start_batch {
        roam::start_batch(chat, index);
        ui.request_repaint();
    } else if stop_batch {
        roam::stop_batch(chat, index);
        ui.request_repaint();
    }
}
