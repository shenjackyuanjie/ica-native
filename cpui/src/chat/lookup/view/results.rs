//! 检索结果列表与可定位的消息行。

use crate::chat::lookup::Tab;
use crate::chat::lookup::archive::{self, Hit, SenderScope};
use crate::chat::lookup::view::senders::senders;
use crate::chat::lookup::view::{Action, avatar};
use crate::model::Chat;
use cpui::{IconName, Ui};

pub fn results(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) -> Option<Action> {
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

pub fn hit_row(ui: &mut Ui<'_>, chat: &Chat, hit: &Hit, cross: bool, located: bool) -> bool {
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
