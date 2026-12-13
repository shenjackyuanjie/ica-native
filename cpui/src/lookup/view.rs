//! 高级检索与历史漫游工具弹窗视图：会话检索(C04)、全局检索(C05)、按发送者(C06)、历史漫游(C02/C03)。

use cpui::{IconName, Ui};

use super::Tab;
use super::archive::{self, Hit, SenderScope};
use super::roam;
use crate::model::Chat;

pub const DIALOG: &str = "ica-lookup-tools";

pub fn show_dialog(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    if std::mem::take(&mut chat.rooms[index].lookup.tools_opening) {
        ui.open_dialog(DIALOG);
    }
    if !chat.rooms[index].lookup.tools_open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    }
    if let Some(wait) = archive::check_timeouts(chat, index) {
        ui.request_repaint_after(wait);
    }
    if let Some(wait) = roam::tick(chat, index) {
        ui.request_repaint_after(wait);
    }

    let mut close = false;
    let mut jump: Option<Hit> = None;
    let height = (ui.window_size().1 - 140.0).clamp(320.0, 580.0);
    let room_name = chat.rooms[index].name.clone();
    ui.dialog(DIALOG)
        .title(format!("历史与检索 · {room_name}"))
        .children(|ui| {
            ui.column().w_fill().h(height).gap(10).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.segmented(&mut chat.rooms[index].lookup.tab)
                        .w_fill()
                        .aria_label("检索模式")
                        .children(|g| {
                            g.item(Tab::Room, "会话检索");
                            g.item(Tab::Global, "全局检索");
                            g.item(Tab::Sender, "按发送者");
                            g.item(Tab::Roam, "历史漫游");
                        });
                    if ui.button("关闭面板").ghost().small().clicked() {
                        close = true;
                    }
                });
                let tab = chat.rooms[index].lookup.tab;
                match tab {
                    Tab::Room => show_room_tab(ui, chat, index, &mut jump),
                    Tab::Global => show_global_tab(ui, chat, index, &mut jump),
                    Tab::Sender => show_sender_tab(ui, chat, index, &mut jump),
                    Tab::Roam => show_roam_tab(ui, chat, index),
                }
            });
        });

    if let Some(hit) = jump {
        archive::jump_to_hit(chat, &hit);
        close = true;
        ui.request_repaint();
    }
    if close || !ui.is_dialog_open(DIALOG) {
        if let Some(room) = chat.rooms.get_mut(index) {
            room.lookup.tools_open = false;
        }
        ui.close_dialog(DIALOG);
    }
}

fn show_room_tab(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, jump: &mut Option<Hit>) {
    let mut submit = false;
    let mut more = false;
    {
        let a = &mut chat.rooms[index].lookup.archive;
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let kw = ui
                .text_input(&mut a.form.keyword)
                .placeholder("关键词（正文或文件名）")
                .aria_label("会话检索关键词")
                .clearable()
                .w_fill()
                .response();
            if kw.submitted() {
                submit = true;
            }
            if ui
                .button("开始检索")
                .primary()
                .small()
                .disabled(a.loading())
                .clicked()
            {
                submit = true;
            }
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let s = ui
                .text_input(&mut a.form.start)
                .placeholder("起始日期 YYYY-MM-DD")
                .aria_label("起始日期")
                .w_fill()
                .response();
            let e = ui
                .text_input(&mut a.form.end)
                .placeholder("结束日期 YYYY-MM-DD")
                .aria_label("结束日期")
                .w_fill()
                .response();
            if s.submitted() || e.submitted() {
                submit = true;
            }
        });
        if let Some(err) = &a.error {
            ui.text(err).text_sm();
        }
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            if a.loading() {
                ui.spinner();
                ui.text("正在检索服务端与本地消息…").text_sm().muted();
            } else if a.started() {
                ui.text(format!("共找到 {} 条记录", a.results.len()))
                    .text_sm()
                    .muted();
            } else {
                ui.text("支持关键词与起止日期筛选，点击结果跳转并自动回溯上下文")
                    .text_sm()
                    .muted();
            }
        });
        let results = a.results.clone();
        let has_more = a.more;
        let loading = a.loading();
        ui.scroll().fill().gap(6).children(|ui| {
            if results.is_empty() && a.started() && !loading {
                ui.text("未找到匹配消息").muted().text_sm();
            }
            for (idx, hit) in results.iter().enumerate() {
                ui.key(("room-hit", idx, hit.time), |ui| {
                    if render_hit_row(ui, hit, false, "定位消息") {
                        *jump = Some(hit.clone());
                    }
                });
            }
            if has_more && !loading && ui.button("加载更多").outline().small().clicked() {
                more = true;
            }
        });
    }
    if submit {
        archive::request_room(chat, index, false);
        ui.request_repaint();
    } else if more {
        archive::request_room(chat, index, true);
        ui.request_repaint();
    }
}

fn show_global_tab(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, jump: &mut Option<Hit>) {
    let mut submit = false;
    let mut stop = false;
    {
        let g = &mut chat.rooms[index].lookup.global;
        let running = g.running();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let kw = ui
                .text_input(&mut g.form.keyword)
                .placeholder("跨所有会话检索关键词")
                .aria_label("全局检索关键词")
                .clearable()
                .w_fill()
                .response();
            if kw.submitted() && !running {
                submit = true;
            }
            if ui
                .button("开始全局检索")
                .primary()
                .small()
                .disabled(running)
                .clicked()
            {
                submit = true;
            }
            if running && ui.button("停止检索").outline().small().clicked() {
                stop = true;
            }
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let s = ui
                .text_input(&mut g.form.start)
                .placeholder("起始日期 YYYY-MM-DD")
                .aria_label("全局起始日期")
                .w_fill()
                .response();
            let e = ui
                .text_input(&mut g.form.end)
                .placeholder("结束日期 YYYY-MM-DD")
                .aria_label("全局结束日期")
                .w_fill()
                .response();
            if (s.submitted() || e.submitted()) && !running {
                submit = true;
            }
        });
        if let Some(err) = &g.error {
            ui.text(err).text_sm();
        }
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            if running {
                ui.spinner();
                ui.text(format!(
                    "正在全局检索：{} / {} 个会话 · 命中 {} 条",
                    g.searched_rooms,
                    g.total_rooms,
                    g.results.len()
                ))
                .text_sm()
                .muted();
            } else if g.started() {
                let suffix = if g.stopped { "（已停止）" } else { "" };
                ui.text(format!(
                    "已检索 {} / {} 个会话 · 命中 {} 条{suffix}",
                    g.searched_rooms,
                    g.total_rooms,
                    g.results.len()
                ))
                .text_sm()
                .muted();
            } else {
                ui.text("跨当前账号所有会话检索关键词或日期范围，点击自动切房并定位")
                    .text_sm()
                    .muted();
            }
        });
        let results = g.results.clone();
        let started = g.started();
        ui.scroll().fill().gap(6).children(|ui| {
            if results.is_empty() && started && !running {
                ui.text("全局未找到匹配消息").muted().text_sm();
            }
            for (idx, hit) in results.iter().enumerate() {
                ui.key(("global-hit", idx, hit.room_id, hit.time), |ui| {
                    if render_hit_row(ui, hit, true, "切房定位") {
                        *jump = Some(hit.clone());
                    }
                });
            }
        });
    }
    if submit {
        archive::request_global(chat, index);
        ui.request_repaint();
    } else if stop {
        chat.rooms[index].lookup.global.stop();
        ui.request_repaint();
    }
}

fn show_sender_tab(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, jump: &mut Option<Hit>) {
    let mut submit = false;
    let mut more = false;
    let mut stop = false;
    let mut picked_sender: Option<(i64, String)> = None;
    let candidates = archive::known_senders(&chat.rooms[index]);
    {
        let s = &mut chat.rooms[index].lookup.sender;
        let running = s.running();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.segmented(&mut s.scope)
                .aria_label("发送者检索范围")
                .children(|g| {
                    g.item(SenderScope::CurrentRoom, "当前会话");
                    g.item(SenderScope::AllRooms, "跨群检索");
                });
            ui.spacer();
            if !s.form.selected_name.is_empty() {
                ui.text(format!("目标：{}", s.form.selected_name))
                    .text_sm()
                    .muted();
            }
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let q = ui
                .text_input(&mut s.form.query)
                .placeholder("输入发送者 QQ 号或昵称")
                .aria_label("发送者QQ号或昵称")
                .clearable()
                .w_fill()
                .response();
            if q.changed() {
                s.form.selected_id = None;
            }
            if q.submitted() && !running {
                submit = true;
            }
            if ui
                .button("查发言记录")
                .primary()
                .small()
                .disabled(running)
                .clicked()
            {
                submit = true;
            }
            if running && ui.button("停止检索").outline().small().clicked() {
                stop = true;
            }
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let st = ui
                .text_input(&mut s.form.start)
                .placeholder("起始日期 YYYY-MM-DD")
                .aria_label("发送者起始日期")
                .w_fill()
                .response();
            let en = ui
                .text_input(&mut s.form.end)
                .placeholder("结束日期 YYYY-MM-DD")
                .aria_label("发送者结束日期")
                .w_fill()
                .response();
            if (st.submitted() || en.submitted()) && !running {
                submit = true;
            }
        });
        if !candidates.is_empty() {
            ui.flow().w_fill().gap(4).items_center().children(|ui| {
                ui.text("近期发言人：").text_sm().muted();
                for (sid, name) in &candidates {
                    let label = if *sid > 0 {
                        format!("{name}({sid})")
                    } else {
                        name.clone()
                    };
                    if ui.button(label).ghost().small().clicked() {
                        picked_sender = Some((*sid, name.clone()));
                    }
                }
            });
        }
        if let Some(err) = &s.error {
            ui.text(err).text_sm();
        }
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            if running {
                ui.spinner();
                ui.text(format!(
                    "正在检索发言记录：{} / {} 个会话 · 命中 {} 条",
                    s.searched_rooms,
                    s.total_rooms.max(1),
                    s.results.len()
                ))
                .text_sm()
                .muted();
            } else if s.started() {
                ui.text(format!("共找到 {} 条发言记录", s.results.len()))
                    .text_sm()
                    .muted();
            } else {
                ui.text("输入发送者 QQ 号可从服务端拉取完整发言时间线，支持跨群筛选")
                    .text_sm()
                    .muted();
            }
        });
        let results = s.results.clone();
        let cross_room = s.scope == SenderScope::AllRooms;
        let has_more = s.more && !cross_room;
        let started = s.started();
        ui.scroll().fill().gap(6).children(|ui| {
            if results.is_empty() && started && !running {
                ui.text("未找到该发送者的发言记录").muted().text_sm();
            }
            for (idx, hit) in results.iter().enumerate() {
                ui.key(("sender-hit", idx, hit.room_id, hit.time), |ui| {
                    if render_hit_row(ui, hit, cross_room, "定位发言") {
                        *jump = Some(hit.clone());
                    }
                });
            }
            if has_more && !running && ui.button("加载更多").outline().small().clicked() {
                more = true;
            }
        });
    }
    if let Some((sid, name)) = picked_sender {
        let s = &mut chat.rooms[index].lookup.sender;
        s.form.selected_id = (sid > 0).then_some(sid);
        s.form.selected_name = name.clone();
        s.form.query = if sid > 0 { sid.to_string() } else { name };
        archive::request_sender(chat, index, false);
        ui.request_repaint();
    } else if submit {
        archive::request_sender(chat, index, false);
        ui.request_repaint();
    } else if more {
        archive::request_sender(chat, index, true);
        ui.request_repaint();
    } else if stop {
        chat.rooms[index].lookup.sender.stop();
        ui.request_repaint();
    }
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
                        .font_semibold();
                    ui.spacer();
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

fn render_hit_row(ui: &mut Ui<'_>, hit: &Hit, show_room: bool, action: &str) -> bool {
    let t = ui.theme();
    let mut clicked = false;
    ui.row()
        .w_fill()
        .p(8)
        .gap(8)
        .rounded(8)
        .bg(t.muted)
        .items_center()
        .children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    if show_room {
                        ui.text(format!("[{}]", hit.room_name))
                            .text_sm()
                            .font_semibold();
                    }
                    if hit.sender_id > 0 {
                        ui.text(&hit.author)
                            .text_sm()
                            .font_medium()
                            .tooltip(format!("QQ {}", hit.sender_id));
                    } else {
                        ui.text(&hit.author).text_sm().font_medium();
                    }
                    ui.spacer();
                    ui.text(archive::format_time(hit.time)).text_sm().muted();
                });
                ui.text(&hit.summary).text_sm().line_clamp(2);
            });
            if ui.button(action).outline().small().clicked() {
                clicked = true;
            }
        });
    clicked
}
