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
// 合并与逐条转发都走 Socket.IO；完整事件载荷超出此值时改用普通图片上传或提示，避免断开主连接。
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

/// 逐条发送一批消息到各目标：较短的 raw 载荷直接提交，超过 Socket.IO 安全上限的内嵌图片改走普通上传。
///
/// 这是在线逐条转发与合并转发降级共用的唯一发送入口，保证两条路径遵守同一套帧大小限制。
/// raw 分支保留文本、表情、内嵌语音等 OneBot 元素；需要走普通上传时只保留本地图片与正文。
/// 合并转发降级会牺牲合并卡片和原始发送者外观，但不把用户的消息静默丢掉。
fn send_individually(chat: &mut Chat, messages: &[Message], targets: &[usize]) -> ForwardOutcome {
    let attempted = messages.len().saturating_mul(targets.len());
    let mut queued = 0usize;
    for &target_idx in targets {
        let target_remote = chat.rooms[target_idx].remote_id;
        for message in messages {
            let raw = Value::Array(elements(message, false));
            // 核心层 send_raw_message 会把 raw.to_string() 填进 sendMessage 的 content 字符串字段，
            // 再用 Socket.IO 发出。这里复现该包装并计量实际序列化长度：JSON 的转义与引号也计入
            // 预算，避免只量 raw 数组时低估帧大小；无法序列化时按超限处理，不能冒险发送大帧。
            let frame_bytes = serde_json::to_vec(&json!({
                "messageType": "raw",
                "roomId": target_remote,
                "content": raw.to_string(),
            }))
            .map_or(usize::MAX, |bytes| bytes.len());
            // 小载荷继续走 raw，保留更多原始消息元素；提交被拒绝时计入 skipped，不假装成功。
            let submitted = if frame_bytes <= MAX_FORWARD_SOCKET_BYTES
                && chat.submit_to_room(
                    target_idx,
                    IcaCommand::SendRawMessage {
                        room_id: target_remote,
                        content: raw,
                    },
                ) {
                true
            } else {
                // 大载荷按一条普通的新消息发送：图片走核心的 HTTP 上传通道，不再塞进 Socket.IO。
                // 只留下目标会话能重新发送的字段，清掉来源消息的身份、引用、转发卡片、附件清单
                // 与仅用于展示/提及的标记；否则普通发送会把来源元数据当成当前用户的操作。
                let mut upload = message.clone();
                upload.id = 0;
                upload.remote_id.clear();
                upload.mentions.clear();
                upload.super_face = false;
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
                for picture in &mut upload.images {
                    // 即使来源是贴图库图片，降级后也走普通图片上传，不擅自套用表情发送通道。
                    picture.sticker = false;
                }
                // 临时收起目标会话正在编辑的引用，确保回退发送的是独立消息，发送后原样放回。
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
                            let accent = ui.theme().accent;
                            let row = ui.row().w_fill().p(6).gap(8).items_center().rounded(8);
                            let row = if checked {
                                row.bg(accent.alpha(0.10))
                            } else {
                                row.hover(|style| style.bg(accent.alpha(0.08)))
                            };
                            let ((checkbox_changed, overlay), row_response) = row
                                .children_with_response(|ui| {
                                    let checkbox_changed = ui
                                        .checkbox(&mut checked, "")
                                        .aria_label(format!(
                                            "选择转发目标：{name}（{tag} {number}）"
                                        ))
                                        .changed();
                                    crate::chat::shell::room_avatar(ui, chat, room, 34.0);
                                    ui.column().w_fill().gap(2).children(|ui| {
                                        ui.text(&name).font_medium().truncate().w_fill();
                                        ui.text(format!("{tag} · {number}"))
                                            .text_sm()
                                            .muted()
                                            .truncate();
                                    });
                                    let overlay = ui
                                        .button("")
                                        .link()
                                        .absolute()
                                        .inset(0)
                                        .aria_label(format!(
                                            "选择转发目标：{name}（{tag} {number}）"
                                        ))
                                        .response();
                                    (checkbox_changed, overlay)
                                });
                            // 复选框只是状态指示；透明按钮覆盖整张卡片，让头像、名称和空白区域
                            // 都能完成同一项选择。若底层复选框先消费了事件，就不再重复切换。
                            let clicked = overlay.clicked() || row_response.clicked();
                            let changed = if checkbox_changed {
                                true
                            } else if clicked {
                                checked = !checked;
                                true
                            } else {
                                false
                            };
                            if row_response.hovered() {
                                ui.set_cursor(cpui::CursorIcon::Pointer);
                            }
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
            // 先按原有 48 MiB/目标预算做整批预检：超限时一条都不发，避免只完成一部分目标。
            let Some(_) = collect_payloads(
                messages.iter().map(|m| Value::Array(elements(m, false))),
                targets.len(),
                MAX_FORWARD_BYTES,
            ) else {
                ui.toast("本批转发内容过大，请减少图片、消息或目标后再试")
                    .warning();
                return false;
            };
            let messages: Vec<Message> = messages.into_iter().cloned().collect();
            let outcome = send_individually(chat, &messages, &targets);
            notify(ui, false, outcome);
            return true;
        }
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
        let origin = (source_group && !dlg.hide_sender).then(|| source_remote.saturating_abs());
        // 核心层 makeForward 检查的是 [nodes, direct_message, origin, target_room_id] 的序列化长度，
        // 而不是单独 nodes。这里逐个目标用同样的借用元组计量（不会克隆大图节点），任一目标超过
        // 安全上限就整批降级，避免刚好越过边界时核心层拒绝而用户只看到笼统的提交失败。
        let payload_too_large = targets.iter().any(|&target_idx| {
            let target_remote = chat.rooms[target_idx].remote_id;
            serde_json::to_vec(&(&nodes, target_remote > 0, origin, target_remote))
                .map_or(usize::MAX, |bytes| bytes.len())
                > MAX_FORWARD_SOCKET_BYTES
        });
        if payload_too_large {
            // 合并转发原本每个目标只占一条命令，降级后变成 消息数 × 目标数 条逐条发送命令。
            // 必须重新遵守非合并转发的单次命令上限；超限时不派发任何命令，并保留弹窗与当前选择。
            if messages.len().saturating_mul(targets.len()) > MAX_FORWARD_COMMANDS {
                ui.toast(
                    "合并转发载荷较大，改用逐条发送会超过单次 64 条上限，请减少消息或目标后重试",
                )
                .warning();
                return false;
            }
            let fallback_messages: Vec<Message> =
                messages.iter().map(|message| (*message).clone()).collect();
            // 与“逐条转发”共用同一套原始元素构建和大小判断，避免回退路径自身再次触发大帧断联。
            let outcome = send_individually(chat, &fallback_messages, &targets);
            ui.toast("合并转发载荷较大，已改为逐条发送；图片将改走普通上传通道")
                .warning();
            notify(ui, false, outcome);
            return true;
        }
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
