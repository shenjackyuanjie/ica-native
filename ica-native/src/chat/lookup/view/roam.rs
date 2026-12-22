//! 漫游页：当前会话历史与近期会话的批量拉取。

use crate::chat::lookup::roam;
use crate::model::Chat;
use cpui::{IconName, Ui};

pub fn show_roam_tab(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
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
