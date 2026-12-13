//! 发送只入队一次。Bridge 的失败回报没有客户端流水号，不能猜测失败的是哪一条。
//! 每个会话保留独立副本，人工恢复只写空草稿，绝不在此重发。

#[cfg(test)]
#[path = "tests/outbox.rs"]
mod tests;

use super::{Bridge, Outcome, messages, target};
use crate::ica::types::message::{Mention, Message as WireMessage};
use crate::model::{Message, Picture, Room};
use cpui::Ui;

#[derive(Default)]
pub struct Outbox {
    entries: Vec<Entry>,
    sequence: u64,
}

struct Entry {
    id: u64,
    text: String,
    images: Vec<Picture>,
    mentions: Vec<Mention>,
    reply: Option<(u64, String)>,
    forwarded: bool,
    uncertain: bool,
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
}

impl Bridge {
    pub fn submit(&mut self, room: &Room, message: &Message, forward: bool) -> Outcome {
        let (handle, remote, state) = target(&mut self.sessions, room)?;
        if remote != room.remote_id {
            return Err("会话已失效");
        }
        // 转发只接受重新选择的正文与本地图片，不能带入目标会话的引用、草稿或来源 @。
        let empty;
        let target = if forward {
            if !message.mentions.is_empty() {
                return Err("转发不能附带成员提醒");
            }
            empty = Room {
                id: room.id,
                account: room.account,
                remote_id: remote,
                ..Room::default()
            };
            &empty
        } else {
            room
        };
        let command = messages::command(target, remote, message)?;
        let pending = &mut state.pending;
        let entry = Entry {
            id: pending.sequence + 1,
            text: message.text.clone(),
            images: message.images.clone(),
            mentions: message.mentions.clone(),
            reply: target.reply.as_ref().map(|r| (r.id, r.remote_id.clone())),
            forwarded: forward,
            uncertain: false,
        };
        // 图片与命令共享 Arc；宁可在入队前提示清理，也不覆盖尚未核实的旧稿。
        if pending.entries.len() >= 64
            || pending.entries.iter().map(Entry::bytes).sum::<usize>() + entry.bytes()
                > 128 * 1024 * 1024
        {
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

impl Outbox {
    pub fn disconnect(&mut self) {
        for entry in &mut self.entries {
            entry.uncertain = true;
        }
    }

    pub fn echo(&mut self, room: &Room, message: &WireMessage) {
        // 协议不携带请求 ID。只结算新到的唯一同文、同引用、无附件回显；
        // 多图在桥端可能被转码，不能仅凭图片数量或空正文认领。
        if message.deleted
            || message.hide
            || message.system
            || message.flash
            || !message.files.is_empty()
            || room.messages.iter().any(|m| m.remote_id == message.msg_id)
        {
            return;
        }
        let mut candidates = self.entries.iter().enumerate().filter(|(_, e)| {
            !e.uncertain
                && e.images.is_empty()
                && e.text == message.content
                && e.reply.as_ref().map(|(_, id)| id) == message.reply.as_ref().map(|r| &r.msg_id)
        });
        if let Some((index, _)) = candidates.next()
            && candidates.next().is_none()
        {
            self.entries.remove(index);
        }
    }

    pub fn failed(&mut self, room: &mut Room) -> &'static str {
        // 同房间连续提交没有逐条 ACK，不以“最后一次”或队首代替真正失败的消息。
        if let [only] = self.entries.as_slice()
            && !only.forwarded
            && !only.uncertain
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
        if room.reply.is_some()
            || !room.draft.is_empty()
            || !room.draft.restore_with_mentions(
                entry.text.clone(),
                entry.images.clone(),
                entry.mentions.clone(),
            )
        {
            return false;
        }
        room.reply = entry.reply.as_ref().and_then(|(local, remote)| {
            room.messages
                .iter()
                .find(|m| m.id == *local && &m.remote_id == remote && !m.system && !m.hidden)
                .map(Message::as_reference)
        });
        self.entries.remove(index);
        true
    }

    fn show(&mut self, ui: &mut Ui<'_>, room: &mut Room) -> bool {
        let key = ("outbox", room.id);
        if self.entries.is_empty() {
            if ui.is_dialog_open(key) {
                ui.close_dialog(key);
            }
            return false;
        }
        if ui
            .button(format!("待核 {}", self.entries.len()))
            .small()
            .w(55)
            .tooltip("查看尚未确认的发送副本")
            .clicked()
        {
            ui.open_dialog(key);
        }
        let mut action = None;
        ui.dialog(key).title("核对发送记录").children(|ui| {
            ui.text(&room.name).truncate().w_fill();
            ui.text("请先核实聊天记录。恢复只填入输入框，移除不撤回消息。副本仅在本次会话中保留。")
                .muted()
                .text_sm();
            let blocked = !room.draft.is_empty() || room.reply.is_some();
            if blocked {
                ui.text("请先处理当前草稿和引用，再恢复其他消息。")
                    .text_sm();
            }
            let height = (ui.window_size().1 - 260.0).clamp(90.0, 350.0);
            ui.scroll().w_fill().h(height).children(|ui| {
                for (index, item) in self.entries.iter().enumerate().rev() {
                    ui.key(item.id, |ui| {
                        ui.column().w_fill().gap(5).p(6).children(|ui| {
                            let kind = if item.forwarded { "转发" } else { "发送" };
                            let status = if item.uncertain {
                                "结果未知"
                            } else {
                                "待核实"
                            };
                            let images = if item.images.is_empty() {
                                String::new()
                            } else {
                                format!(" · {} 张图", item.images.len())
                            };
                            ui.text(format!("{} #{} · {}{}", kind, item.id, status, images))
                                .muted()
                                .text_sm();
                            if !item.text.is_empty() {
                                ui.text(item.text.chars().take(120).collect::<String>())
                                    .truncate()
                                    .w_fill();
                            }
                            ui.row().gap(8).children(|ui| {
                                if ui.button("恢复草稿").small().disabled(blocked).clicked() {
                                    action = Some((index, true));
                                }
                                if ui.button("移除副本").small().ghost().clicked() {
                                    action = Some((index, false));
                                }
                            });
                        });
                    });
                }
            });
            if ui.button("关闭").clicked() {
                ui.close_dialog(key);
            }
        });
        if let Some((index, recover)) = action {
            if !recover {
                self.entries.remove(index);
            } else if self.restore(index, room) {
                ui.close_dialog(key);
                ui.request_repaint();
                return true;
            } else {
                ui.toast("恢复失败，已保留发送副本").warning();
            }
            ui.request_repaint();
        }
        false
    }
}
