//! 转发目标选择与逐条/合并转发执行。

#[cfg(test)]
#[path = "tests/forward.rs"]
mod tests;

use std::cmp::Reverse;
use std::io;

use chrono::Local;
use cpui::Ui;
use serde_json::{Value, json};

use crate::chat::composer::mention_search::MentionQuery;
use crate::chat::groups::room_name;
use crate::chat::message_ops::dialogs::forward_payload::elements;
use crate::chat::message_ops::dialogs::{
    FORWARD_DIALOG, ForwardDialog, ForwardSort, build_forward_node,
};
use crate::ica::{IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Message, Room};

const MAX_FORWARD_BYTES: usize = 48 * 1024 * 1024;
const MAX_FORWARD_COMMANDS: usize = 64;
const MAX_MERGED_MESSAGES: usize = 100;
// makeForward 只能走 Socket.IO；超出此值时改用逐条 raw 或普通图片上传，避免断开主连接。
const MAX_FORWARD_SOCKET_BYTES: usize = 8 * 1024 * 1024;

struct Remaining(usize);

impl io::Write for Remaining {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| io::Error::other("转发内容超限"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 在派发任何命令前计入所有目标的副本，并在构造下一条消息前检查剩余预算。
fn collect_payloads(
    messages: impl IntoIterator<Item = Value>,
    targets: usize,
    budget: usize,
) -> Option<Vec<Value>> {
    let mut remaining = Remaining(budget.checked_div(targets)?);
    messages
        .into_iter()
        .map(|message| {
            remaining.write_all_for_value(&message)?;
            Some(message)
        })
        .collect()
}

impl Remaining {
    fn write_all_for_value(&mut self, value: &Value) -> Option<()> {
        serde_json::to_writer(&mut *self, value).ok()?;
        // 包含数组的元素分隔符。
        self.0 = self.0.checked_sub(1)?;
        Some(())
    }
}

/// 本次转发同步入队的结果；只报告是否交给命令通道，不代表 Bridge 或 QQ 已送达。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardOutcome {
    NoTargets,
    NoneQueued,
    Partial { queued: usize, skipped: usize },
    AllQueued { queued: usize },
}

impl ForwardOutcome {
    pub fn classify(queued: usize, attempted: usize) -> Self {
        if attempted == 0 {
            Self::NoTargets
        } else if queued == 0 {
            Self::NoneQueued
        } else if queued < attempted {
            Self::Partial {
                queued,
                skipped: attempted - queued,
            }
        } else {
            Self::AllQueued { queued }
        }
    }
}

/// 只在同步入队全部成功时给中性等待提示；没有目标、全部或部分未入队都明确告警。
fn notify(ui: &mut Ui<'_>, merged: bool, outcome: ForwardOutcome) {
    let (text, complete) = match outcome {
        ForwardOutcome::NoTargets => ("所选转发目标已不可用，未提交转发".to_owned(), false),
        ForwardOutcome::NoneQueued => ("转发消息未提交，请检查连接或会话状态".to_owned(), false),
        ForwardOutcome::Partial { queued, skipped } if merged => (
            format!("已请求向 {queued} 个会话提交合并转发，{skipped} 个未提交"),
            false,
        ),
        ForwardOutcome::Partial { queued, skipped } => (
            format!("已请求逐条转发 {queued} 条消息，{skipped} 条未提交"),
            false,
        ),
        ForwardOutcome::AllQueued { queued } if merged => (
            format!("已请求向 {queued} 个会话提交合并转发，等待发送结果"),
            true,
        ),
        ForwardOutcome::AllQueued { queued } => (
            format!("已请求逐条转发 {queued} 条消息，等待发送结果"),
            true,
        ),
    };
    if complete {
        ui.toast(text);
    } else {
        ui.toast(text).warning();
    }
}

fn eligible_target(room: &Room, account: usize, demo: bool) -> bool {
    room.account == account && room.id != 0 && (demo || room.remote_id != 0)
}

fn target_number(room: &Room) -> u64 {
    if room.remote_id != 0 {
        room.remote_id.unsigned_abs()
    } else {
        room.id.unsigned_abs()
    }
}

fn targets(chat: &Chat, account: usize, sort: ForwardSort) -> Vec<(usize, &Room)> {
    let demo = chat.is_demo();
    let reading = chat.preferences.reading();
    let mut rooms: Vec<_> = chat
        .rooms
        .iter()
        .enumerate()
        .filter(|(_, room)| eligible_target(room, account, demo))
        .collect();
    match sort {
        ForwardSort::Recent => rooms.sort_by_key(|(_, room)| {
            // 与聊天列表一致：非置顶会话可按通知优先级排序，同级再按最近活动。
            let priority = if reading.sort_priority && !room.pinned {
                room.priority
            } else {
                0
            };
            (!room.pinned, Reverse(priority), Reverse(room.activity_ms))
        }),
        ForwardSort::Number => rooms.sort_by_key(|(_, room)| target_number(room)),
    }
    rooms
}

/// 合并转发载荷太大时仍然发送：可复用的短链走逐条 raw，超大的内嵌图片走普通上传。
/// 这会牺牲合并卡片和匿名节点外观，但不把用户的消息静默丢掉。
fn fallback_large_forward(
    chat: &mut Chat,
    messages: &[Message],
    targets: &[usize],
) -> ForwardOutcome {
    let attempted = messages.len().saturating_mul(targets.len());
    let mut queued = 0usize;
    for &target_idx in targets {
        for message in messages {
            let raw = Value::Array(elements(message, false));
            let raw_bytes = serde_json::to_vec(&raw).map_or(usize::MAX, |bytes| bytes.len());
            let submitted = if raw_bytes <= MAX_FORWARD_SOCKET_BYTES
                && chat.submit_to_room(
                    target_idx,
                    IcaCommand::SendRawMessage {
                        room_id: chat.rooms[target_idx].remote_id,
                        content: raw,
                    },
                ) {
                true
            } else {
                let mut upload = message.clone();
                upload.id = 0;
                upload.remote_id.clear();
                upload.forward = None;
                upload.code = None;
                upload.raw_msg = None;
                upload.downloads.clear();
                upload.reply_files.clear();
                upload.file = None;
                upload.pending_file = None;
                upload.quote = None;
                upload.quote_author = None;
                upload.quote_id = None;
                let reply = chat.rooms[target_idx].reply.take();
                let submitted = chat.send_at(target_idx, upload);
                chat.rooms[target_idx].reply = reply;
                submitted
            };
            queued += usize::from(submitted);
        }
    }
    ForwardOutcome::classify(queued, attempted)
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.forward.take() else {
        if ui.is_dialog_open(FORWARD_DIALOG) {
            ui.close_dialog(FORWARD_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(FORWARD_DIALOG);
    }
    let account = chat.rooms[index].account;
    dlg.targets.retain(|id| {
        chat.rooms
            .iter()
            .any(|room| room.id == *id && eligible_target(room, account, chat.is_demo()))
    });

    let mut submit = false;
    let mut close = false;
    let height = (ui.window_size().1 - 150.0).clamp(240.0, 500.0);
    ui.dialog(FORWARD_DIALOG)
        .title(format!("转发 {} 条消息", dlg.messages.len()))
        .children(|ui| {
            ui.column().w_fill().h(height).gap(10).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.segmented(&mut dlg.merged)
                        .w_fill()
                        .aria_label("转发方式")
                        .children(|g| {
                            g.item(false, "逐条转发");
                            g.item(true, "合并转发");
                        });
                });
                if dlg.merged {
                    ui.checkbox(&mut dlg.hide_sender, "隐藏发送者（匿名转发）");
                }
                ui.segmented(&mut dlg.sort)
                    .w_fill()
                    .aria_label("转发目标排序")
                    .children(|g| {
                        g.item(ForwardSort::Recent, "最近");
                        g.item(ForwardSort::Number, "QQ/群号升序");
                    });
                ui.text_input(&mut dlg.query)
                    .placeholder("搜索名称、拼音、首字母或 QQ/群号…")
                    .aria_label("搜索转发目标会话")
                    .clearable()
                    .w_fill();
                let query = MentionQuery::new(dlg.query.trim());
                let clean_name = chat.preferences.reading().clean_group_names;
                ui.scroll().fill().gap(4).children(|ui| {
                    for (_, room) in targets(chat, account, dlg.sort) {
                        let name = room_name(room, clean_name);
                        let number = target_number(room).to_string();
                        if !query.matches(&name, &number) && !query.matches(&room.name, &number) {
                            continue;
                        }
                        let mut checked = dlg.targets.contains(&room.id);
                        let tag = if room.group { "群" } else { "QQ" };
                        ui.key(("forward-target", room.id), |ui| {
                            let mut changed = false;
                            let accent = ui.theme().accent;
                            let row = ui.row().w_fill().p(6).gap(8).items_center().rounded(8);
                            let row = if checked {
                                row.bg(accent.alpha(0.10))
                            } else {
                                row.hover(|style| style.bg(accent.alpha(0.08)))
                            };
                            row.children(|ui| {
                                changed = ui
                                    .checkbox(&mut checked, "")
                                    .aria_label(format!("选择转发目标：{name}（{tag} {number}）"))
                                    .changed();
                                crate::chat::shell::room_avatar(ui, chat, room, 34.0);
                                ui.column().w_fill().gap(2).children(|ui| {
                                    ui.text(&name).font_medium().truncate().w_fill();
                                    ui.text(format!("{tag} · {number}"))
                                        .text_sm()
                                        .muted()
                                        .truncate();
                                });
                            });
                            if changed {
                                if checked {
                                    dlg.targets.insert(room.id);
                                } else {
                                    dlg.targets.remove(&room.id);
                                }
                            }
                        });
                    }
                });
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(format!("已选 {} 个目标", dlg.targets.len()))
                        .text_sm()
                        .muted();
                    ui.spacer();
                    if ui.button("取消").ghost().clicked() {
                        close = true;
                    }
                    if ui
                        .button("确认转发")
                        .primary()
                        .disabled(dlg.targets.is_empty())
                        .clicked()
                    {
                        submit = true;
                    }
                });
            });
        });

    if submit && execute(ui, chat, index, &dlg) {
        chat.rooms[index].selection.ids.clear();
        ui.close_dialog(FORWARD_DIALOG);
        return;
    }
    if close || !ui.is_dialog_open(FORWARD_DIALOG) {
        ui.close_dialog(FORWARD_DIALOG);
        return;
    }
    chat.rooms[index].selection.forward = Some(dlg);
}

fn execute(ui: &mut Ui<'_>, chat: &mut Chat, source_index: usize, dlg: &ForwardDialog) -> bool {
    // 只读历史库没有发送通道：整条转发（逐条/合并）都直接拒绝，不走演示的本地假发送。
    if chat.is_read_only() {
        ui.toast("只读历史库不能转发消息").warning();
        return false;
    }
    let source_remote = chat.rooms[source_index].remote_id;
    let source_group = chat.rooms[source_index].group;
    let source_account = chat.rooms[source_index].account;
    let messages: Vec<&Message> = chat.rooms[source_index]
        .messages
        .iter()
        .filter(|m| {
            !m.system
                && !m.hidden
                && !m.visibility.flash
                && !m.visibility.deleted
                && !m.visibility.hide
                && dlg.messages.get(&m.id) == Some(&m.content_version)
        })
        .collect();
    if messages.is_empty() || messages.len() != dlg.messages.len() {
        ui.toast("部分来源消息已变化或不可用，请重新选择后转发")
            .warning();
        return false;
    }
    let targets: Vec<usize> = chat
        .rooms
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            eligible_target(r, source_account, chat.is_demo()) && dlg.targets.contains(&r.id)
        })
        .map(|(i, _)| i)
        .collect();
    if targets.is_empty() {
        notify(ui, dlg.merged, ForwardOutcome::NoTargets);
        return false;
    }
    let commands = if dlg.merged {
        targets.len()
    } else {
        messages.len().saturating_mul(targets.len())
    };
    if commands > MAX_FORWARD_COMMANDS || (dlg.merged && messages.len() > MAX_MERGED_MESSAGES) {
        ui.toast("本批转发条数或目标过多，请减少目标或分批转发")
            .warning();
        return false;
    }

    if !dlg.merged {
        let mut sent = 0usize;
        let online = chat.bridge.is_some();
        if online {
            let Some(payloads) = collect_payloads(
                messages.iter().map(|m| Value::Array(elements(m, false))),
                targets.len(),
                MAX_FORWARD_BYTES,
            ) else {
                ui.toast("本批转发内容过大，请减少图片、消息或目标后再试")
                    .warning();
                return false;
            };
            for &target_idx in &targets {
                let target_remote = chat.rooms[target_idx].remote_id;
                for payload in &payloads {
                    if chat.submit_to_room(
                        target_idx,
                        IcaCommand::SendRawMessage {
                            room_id: target_remote,
                            content: payload.clone(),
                        },
                    ) {
                        sent += 1;
                    }
                }
            }
        } else {
            let messages: Vec<_> = messages.into_iter().cloned().collect();
            for &target_idx in &targets {
                for msg in &messages {
                    let mut cloned = msg.clone();
                    cloned.id = 0;
                    cloned.remote_id.clear();
                    cloned.quote = None;
                    cloned.quote_author = None;
                    cloned.quote_id = None;
                    let reply = chat.rooms[target_idx].reply.take();
                    let submitted = chat.send_at(target_idx, cloned);
                    chat.rooms[target_idx].reply = reply;
                    if submitted {
                        sent += 1;
                    }
                }
            }
        }
        notify(ui, false, ForwardOutcome::classify(sent, commands));
        return true;
    }

    if chat.bridge.is_some() {
        let Some(nodes) = collect_payloads(
            messages
                .iter()
                .map(|m| build_forward_node(m, dlg.hide_sender)),
            targets.len(),
            MAX_FORWARD_BYTES,
        ) else {
            ui.toast("本批转发内容过大，请减少图片、消息或目标后再试")
                .warning();
            return false;
        };
        let payload_bytes = serde_json::to_vec(&nodes).map_or(usize::MAX, |bytes| bytes.len());
        if payload_bytes > MAX_FORWARD_SOCKET_BYTES {
            let fallback_messages: Vec<Message> =
                messages.iter().map(|message| (*message).clone()).collect();
            let outcome = fallback_large_forward(chat, &fallback_messages, &targets);
            ui.toast("合并转发载荷较大，已改为逐条发送；图片将改走普通上传通道")
                .warning();
            notify(ui, false, outcome);
            return true;
        }
        let origin = (source_group && !dlg.hide_sender).then(|| source_remote.saturating_abs());
        let mut sent_targets = 0usize;
        for &target_idx in &targets {
            let target_remote = chat.rooms[target_idx].remote_id;
            if chat.submit_to_room(
                target_idx,
                IcaCommand::SendMergedForward {
                    nodes: nodes.clone(),
                    direct_message: target_remote > 0,
                    origin,
                    target_room_id: target_remote,
                },
            ) {
                sent_targets += 1;
            }
        }
        notify(
            ui,
            true,
            ForwardOutcome::classify(sent_targets, targets.len()),
        );
    } else {
        let mut wire_rows = Vec::new();
        for m in &messages {
            let author = if dlg.hide_sender {
                "匿名成员"
            } else {
                m.author.as_str()
            };
            let body = if m.text.trim().is_empty() {
                m.file.as_deref().unwrap_or("[媒体消息]")
            } else {
                m.text.as_str()
            };
            wire_rows.push(json!({
                "_id": format!("fwd-{}", m.id),
                "senderId": if dlg.hide_sender { 10000 } else { m.sender_id },
                "username": author,
                "content": body,
                "time": m.timestamp_ms,
                "files": [],
            }));
        }
        let wire = WireMessage {
            msg_id: "local-forward".into(),
            sender_id: 10001,
            sender_name: "我".into(),
            content: "[Forward: local-demo]".into(),
            code: Value::Array(wire_rows),
            time: Local::now().to_utc(),
            time_text: Local::now().format("%H:%M:%S").to_string(),
            date_text: Local::now().format("%Y/%m/%d").to_string(),
            role: "member".into(),
            files: vec![],
            reply: None,
            at: crate::ica::types::message::At::None,
            deleted: false,
            recall_info: None,
            system: false,
            mirai: Value::Null,
            reveal: false,
            flash: false,
            title: String::new(),
            anonymous_id: None,
            hide: false,
            bubble_id: 1,
            subid: 1,
            head_img: Value::Null,
            raw_msg: None,
            wire: None,
        };
        let card = crate::chat::forward::parse(&wire);
        for &target_idx in &targets {
            let msg = Message {
                text: "[合并转发]".into(),
                forward: card.clone(),
                ..Default::default()
            };
            let reply = chat.rooms[target_idx].reply.take();
            chat.send_at(target_idx, msg);
            chat.rooms[target_idx].reply = reply;
        }
        ui.toast(format!("已向 {} 个会话发送合并转发", targets.len()))
            .success();
    }
    true
}
