//! 发送只入队一次。Bridge 的失败回报没有客户端流水号，不能猜测失败的是哪一条。
//! 每个会话保留独立副本，人工恢复只写空草稿，绝不在此重发。
//! 纯文本按唯一回显直接结算；带图副本要等原图就绪、逐张字节一致才核销。

#[cfg(test)]
#[path = "tests/outbox.rs"]
mod tests;

use crate::bridge::{Bridge, Outcome, messages, target};
use crate::ica::IcaCommand;
use crate::ica::types::message::{Mention, Message as WireMessage, ReplyMessage};
use crate::model::PendingFile;
use crate::model::{Message, Picture, Room};
use cpui::Ui;

/// 纯文本与带图副本各自计数：旧的图片副本再多也不能挡住文字发送。
const MAX_TEXT_COPIES: usize = 64;
const MAX_IMAGE_COPIES: usize = 64;
/// 带图副本的合计上限，图片 Arc 与发送命令共享同一份数据。
const MAX_IMAGE_BYTES: usize = crate::model::MAX_DRAFT_IMAGE_BYTES;

#[derive(Default)]
pub struct Outbox {
    entries: Vec<Entry>,
    sequence: u64,
    /// 批量清理需要再点一次确认，避免误删全部副本。
    confirm_clear: Vec<u64>,
}

struct Entry {
    id: u64,
    text: String,
    /// 面板选中或复制而来的真实超级表情；恢复草稿后重发仍走表情通道。
    super_face: bool,
    images: Vec<Picture>,
    file: Option<PendingFile>,
    mentions: Vec<Mention>,
    reply: Option<(u64, String)>,
    forwarded: bool,
    uncertain: bool,
    echo: Echo,
}

/// 带图副本与回显的核对进度：协议没有逐图 ID，只有原图字节全等才算核销。
enum Echo {
    /// 还没有对得上的回显。
    Missing,
    /// 已绑定一条候选回显消息，原图字节还没全部就绪。
    Waiting(String),
    /// 原图逐张比对后不一致，多半被桥端转码；副本留给人工核对。
    Differ,
}

impl Echo {
    fn is_bound(&self) -> bool {
        !matches!(self, Echo::Missing)
    }
}

impl Entry {
    fn bytes(&self) -> usize {
        self.text.len()
            + self
                .images
                .iter()
                .filter_map(|p| p.bytes.as_ref())
                .map(|b| b.len())
                .sum::<usize>()
    }

    /// 状态文案：回显只是候选，核对通过前不宣称送达。
    fn status(&self) -> &'static str {
        match &self.echo {
            Echo::Waiting(_) => "可能匹配 · 待核对",
            Echo::Differ => "可能匹配 · 原图不一致",
            Echo::Missing if self.uncertain => "结果未知",
            Echo::Missing => "待核实",
        }
    }

    /// 只有以 raw 文字链按字面发出的手打超级表情才持有待核回执。
    fn is_raw_marker(&self) -> bool {
        self.images.is_empty()
            && self.file.is_none()
            && !self.super_face
            && crate::chat::superface::parse(&self.text).is_some()
    }
}

/// 回显能对上的图片数量：附件全是图片时返回附件数，混有普通附件时返回 `None`。
///
/// 桥端按 media 顺序一图一附件，转码只改格式与尺寸，数量不会变；
/// 普通附件不会出现在带图副本里，出现就说明这条回显不能当任何副本的答案。
fn image_count(message: &WireMessage) -> Option<usize> {
    message
        .files
        .iter()
        .all(|file| {
            let kind = file.file_type.to_ascii_lowercase();
            kind == "image" || kind.starts_with("image/")
        })
        .then_some(message.files.len())
}

/// 回显消息与副本逐张比对原图字节；任一张还没加载就返回 `None`，绝不为核对额外下载。
fn same_images(entry: &Entry, message: &Message) -> Option<bool> {
    if message.images.len() != entry.images.len() {
        return Some(false);
    }
    for (local, echo) in entry.images.iter().zip(&message.images) {
        let (Some(local), Some(echo)) = (local.bytes.as_ref(), echo.bytes.as_ref()) else {
            return None;
        };
        if local != echo {
            return Some(false);
        }
    }
    Some(true)
}

impl Bridge {
    pub fn send(&mut self, room: &Room, message: &Message) -> Outcome {
        let reply = room.reply.as_ref().map(|r| (r.id, r.remote_id.clone()));
        self.enqueue_message(room, message, reply, false, |remote| {
            messages::command(room, remote, message)
        })
    }

    /// 加一只使用来源消息的引用，不读取或清空目标输入框。
    pub fn send_repeat(
        &mut self,
        room: &Room,
        message: &Message,
        reply: Option<(u64, ReplyMessage)>,
    ) -> Outcome {
        if !message.mentions.is_empty() {
            return Err("转发不能附带成员提醒");
        }
        let reference = reply.as_ref().map(|(local, r)| (*local, r.msg_id.clone()));
        self.enqueue_message(room, message, reference, true, |remote| {
            messages::command_with_reply(room, remote, message, reply.map(|(_, reply)| reply))
        })
    }

    fn enqueue_message(
        &mut self,
        room: &Room,
        message: &Message,
        reply: Option<(u64, String)>,
        forwarded: bool,
        command: impl FnOnce(i64) -> Result<IcaCommand, &'static str>,
    ) -> Outcome {
        let (handle, remote, state) = target(&mut self.sessions, room)?;
        if remote != room.remote_id {
            return Err("会话已失效");
        }
        let command = command(remote)?;
        let pending = &mut state.pending;
        let id = pending.sequence + 1;
        // raw 文字待核副本用本地流水号绑定本次提交；普通直发、猜拳等继续走无回执命令。
        let command = match command {
            IcaCommand::SendRawMessage { room_id, content } => IcaCommand::SendRawMessageTracked {
                room_id,
                content,
                receipt: id,
            },
            command => command,
        };
        let entry = Entry {
            id,
            text: message.text.clone(),
            super_face: message.super_face,
            images: message.images.clone(),
            file: message.pending_file.clone(),
            mentions: message.mentions.clone(),
            reply,
            forwarded,
            uncertain: false,
            echo: Echo::Missing,
        };
        // 图片与命令共享 Arc；宁可在入队前提示清理，也不覆盖尚未核实的旧稿。
        let images = pending
            .entries
            .iter()
            .filter(|entry| !entry.images.is_empty())
            .count();
        let texts = pending.entries.len() - images;
        let full = if entry.images.is_empty() {
            texts >= MAX_TEXT_COPIES
        } else {
            images >= MAX_IMAGE_COPIES
                || pending
                    .entries
                    .iter()
                    .filter(|entry| !entry.images.is_empty())
                    .map(Entry::bytes)
                    .sum::<usize>()
                    + entry.bytes()
                    > MAX_IMAGE_BYTES
        };
        if full {
            return Err("发送副本已满，请先打开「待核」核对并移除已送达的副本");
        }
        handle.send(command).map_err(|_| "连接已关闭，消息未提交")?;
        pending.sequence = entry.id;
        pending.entries.push(entry);
        Ok(())
    }

    /// 由当前窗口实际展示的会话调用，断线也允许找回。返回值表示需聚焦输入框。
    pub fn outbox(&mut self, ui: &mut Ui<'_>, room: &mut Room) -> bool {
        let Some(state) = self
            .sessions
            .get_mut(&room.account)
            .and_then(|s| s.rooms.get_mut(&room.remote_id))
            .filter(|state| state.local_id == room.id)
        else {
            return false;
        };
        state.pending.show(ui, room)
    }
}

/// 对话框里一次操作的结果。
enum Action {
    Restore(usize),
    Remove(usize),
    ClearEchoed,
}

impl Outbox {
    pub fn disconnect(&mut self) {
        for entry in &mut self.entries {
            entry.uncertain = true;
        }
    }

    /// 还没收到回显的副本数量；红点只按这个数字提示。
    pub fn unconfirmed(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| !entry.echo.is_bound())
            .count()
    }

    /// 收到回显的副本数量，供批量清理入口展示。
    fn echoed(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.echo.is_bound())
            .count()
    }

    /// 把一条新到的自消息回显对回副本。
    ///
    /// 纯文本没有逐图凭据可核对，维持原规则：同文、同引用且候选唯一才结算。
    /// 带图回显只绑定候选消息 ID，同一批同形副本分不清，核销留给 `verify`。
    pub fn echo(&mut self, room: &Room, message: &WireMessage) {
        if message.msg_id.is_empty()
            || message.deleted
            || message.hide
            || message.system
            || message.flash
            || room.messages.iter().any(|m| m.remote_id == message.msg_id)
        {
            return;
        }
        // 桥端按 media 顺序一图一附件，转码只改格式尺寸，数量不会变；
        // 混入普通附件的回显不属于任何带图副本。
        let Some(images) = image_count(message) else {
            return;
        };
        let reply = message.reply.as_ref().map(|r| &r.msg_id);
        if images == 0 {
            let mut candidates = self.entries.iter().enumerate().filter(|(_, entry)| {
                !entry.uncertain
                    && entry.images.is_empty()
                    && entry.file.is_none()
                    && entry.text == message.content
                    && entry.reply.as_ref().map(|(_, id)| id) == reply
            });
            if let Some((index, _)) = candidates.next()
                && candidates.next().is_none()
            {
                self.entries.remove(index);
            }
            return;
        }
        let Some(entry) = self.entries.iter_mut().find(|entry| {
            !entry.uncertain
                && !entry.echo.is_bound()
                && entry.images.len() == images
                && entry.text == message.content
                && entry.reply.as_ref().map(|(_, id)| id) == reply
        }) else {
            return;
        };
        entry.echo = Echo::Waiting(message.msg_id.clone());
    }

    /// 原图就绪后逐张核对带图副本：每张原始字节都一致才核销，缺证据一律保留。
    pub fn verify(&mut self, room: &Room) {
        self.entries.retain_mut(|entry| {
            let Echo::Waiting(id) = &entry.echo else {
                return true;
            };
            let Some(message) = room
                .messages
                .iter()
                .rev()
                .find(|m| m.remote_id == *id && m.mine && !m.hidden && !m.system)
            else {
                return true;
            };
            let Some(same) = same_images(entry, message) else {
                return true;
            };
            if same {
                self.confirm_clear.retain(|id| *id != entry.id);
                return false;
            }
            entry.echo = Echo::Differ;
            true
        });
    }

    /// 结算与 `receipt` 精确绑定的 raw 文字待核副本。
    ///
    /// 没有流水号或流水号不对应 raw 文字副本时返回 `None`，绝不按房间或文字
    /// 猜测归属。命中时只处理该副本；草稿不可写时把这一份标为待核实。
    pub fn raw_failed(&mut self, receipt: u64, room: &mut Room) -> Option<&'static str> {
        let index = self.entries.iter().position(|entry| {
            entry.id == receipt
                && entry.is_raw_marker()
                && !entry.uncertain
                && !entry.echo.is_bound()
        })?;
        if self.entries.len() == 1 && !self.entries[index].forwarded && self.restore(0, room) {
            return Some("草稿已恢复，请核实记录后再发送");
        }
        self.entries[index].uncertain = true;
        Some(if self.entries.is_empty() {
            "发送结果不确定，请先核实聊天记录"
        } else {
            "发送结果不确定，请在原会话「待核」中找回"
        })
    }

    pub fn failed(&mut self, room: &mut Room) -> &'static str {
        // 同房间连续提交没有逐条 ACK，不以“最后一次”或队首代替真正失败的消息。
        // 已有回显的副本不再写回草稿：那多半正是重复发送该消息的原因。
        if let [only] = self.entries.as_slice()
            && !only.forwarded
            && only.file.is_none()
            && !only.uncertain
            && matches!(only.echo, Echo::Missing)
            && self.restore(0, room)
        {
            return "草稿已恢复，请核实记录后再发送";
        }
        self.disconnect();
        if self.entries.is_empty() {
            "发送结果不确定，请先核实聊天记录"
        } else {
            "发送结果不确定，请在原会话「待核」中找回"
        }
    }

    fn restore(&mut self, index: usize, room: &mut Room) -> bool {
        let entry = &self.entries[index];
        let reply = entry.reply.as_ref().and_then(|(local, remote)| {
            room.messages
                .iter()
                .find(|m| {
                    (*local == 0 || m.id == *local)
                        && m.remote_id == *remote
                        && !m.system
                        && !m.hidden
                        && !m.visibility.deleted
                })
                .map(Message::as_reference)
        });
        if room.reply.is_some()
            || !room.draft.is_empty()
            || (entry.forwarded && entry.reply.is_some() && reply.is_none())
            || !room.draft.restore_with_attachments(
                entry.text.clone(),
                entry.images.clone(),
                entry.file.clone(),
                entry.mentions.clone(),
            )
        {
            return false;
        }
        if entry.super_face {
            // 正文整串仍是合法标记才恢复意图；面板来源与复制来源都不会在重发时退化成普通文字。
            room.draft.mark_super_face();
        }
        room.reply = reply;
        self.entries.remove(index);
        true
    }

    fn show(&mut self, ui: &mut Ui<'_>, room: &mut Room) -> bool {
        let key = ("outbox", room.id);
        if self.entries.is_empty() {
            self.confirm_clear.clear();
            if ui.is_dialog_open(key) {
                ui.close_dialog(key);
            }
            return false;
        }
        // 红点只统计还没收到回显的副本；有回显的走「核对」入口或批量清理。
        let unconfirmed = self.unconfirmed();
        let badge = if unconfirmed > 0 {
            ui.button(format!("待核 {unconfirmed}"))
                .small()
                .w(55)
                .tooltip("查看尚未收到回显的发送副本")
        } else {
            ui.button(format!("核对 {}", self.entries.len()))
                .small()
                .ghost()
                .w(55)
                .tooltip("查看已收到回显、仍待确认的发送副本")
        };
        if badge.clicked() {
            ui.open_dialog(key);
        }
        let echoed = self.echoed();
        // 确认只覆盖按下“移除”时已有的匹配副本，不波及后来才到达的回显。
        let mut confirm = std::mem::take(&mut self.confirm_clear);
        if !ui.is_dialog_open(key) {
            confirm.clear();
        }
        let mut action = None;
        ui.dialog(key).title("核对发送记录").children(|ui| {
            ui.text(&room.name).truncate().w_fill();
            ui.text("请先核实聊天记录：恢复只填入输入框，移除不撤回消息，副本仅在本次会话中保留。")
                .muted()
                .text_sm();
            let blocked = !room.draft.is_empty() || room.reply.is_some();
            if blocked {
                ui.text("请先处理当前草稿和引用，再恢复其他消息。")
                    .text_sm();
            }
            let height = (ui.window_size().1 - 330.0)
                .clamp(80.0, 350.0)
                .min(98.0 * self.entries.len() as f32);
            ui.scroll().w_fill().h(height).children(|ui| {
                for (index, item) in self.entries.iter().enumerate().rev() {
                    ui.key(item.id, |ui| {
                        ui.column().w_fill().gap(5).p(6).children(|ui| {
                            let kind = if item.forwarded { "转发" } else { "发送" };
                            let images = if item.images.is_empty() {
                                String::new()
                            } else {
                                format!(" · {} 张图", item.images.len())
                            };
                            ui.text(format!(
                                "{} #{} · {}{}",
                                kind,
                                item.id,
                                item.status(),
                                images
                            ))
                            .muted()
                            .text_sm();
                            if !item.text.is_empty() {
                                ui.text(item.text.chars().take(120).collect::<String>())
                                    .truncate()
                                    .w_fill();
                            }
                            if let Some(file) = &item.file {
                                ui.text(&file.name).truncate().w_fill();
                            }
                            ui.row().gap(8).children(|ui| {
                                if ui.button("恢复草稿").small().disabled(blocked).clicked() {
                                    action = Some(Action::Restore(index));
                                }
                                if ui.button("移除副本").small().ghost().clicked() {
                                    action = Some(Action::Remove(index));
                                }
                            });
                        });
                    });
                }
            });
            // 有回显的图片副本证明不了送达，只能由用户确认后批量清理，别让旧副本堆满。
            if echoed > 0 {
                if !confirm.is_empty() {
                    ui.text(format!(
                        "确认移除 {} 份可能匹配的副本？只删本地副本，不撤回消息。",
                        confirm.len()
                    ))
                    .text_sm();
                    ui.row().gap(8).children(|ui| {
                        if ui.button("确认移除").small().danger().clicked() {
                            action = Some(Action::ClearEchoed);
                        }
                        if ui.button("取消").small().ghost().clicked() {
                            confirm.clear();
                        }
                    });
                } else if ui
                    .button(format!("移除可能匹配的副本（{echoed}）"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    confirm = self
                        .entries
                        .iter()
                        .filter(|e| e.echo.is_bound())
                        .map(|e| e.id)
                        .collect();
                }
            }
            if ui.button("关闭").clicked() {
                ui.close_dialog(key);
            }
        });
        self.confirm_clear = confirm;
        match action {
            Some(Action::ClearEchoed) => {
                self.entries
                    .retain(|entry| !self.confirm_clear.contains(&entry.id));
                self.confirm_clear.clear();
                ui.request_repaint();
            }
            Some(Action::Remove(index)) => {
                self.entries.remove(index);
                self.confirm_clear.clear();
                ui.request_repaint();
            }
            Some(Action::Restore(index)) => {
                if self.restore(index, room) {
                    ui.close_dialog(key);
                    ui.request_repaint();
                    return true;
                }
                ui.toast("恢复失败，已保留发送副本").warning();
                ui.request_repaint();
            }
            None => {}
        }
        false
    }
}
