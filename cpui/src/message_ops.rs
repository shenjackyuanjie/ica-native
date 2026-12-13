//! 多选只保存当前会话的本地消息键，复制时重新读取可见内容。

#[cfg(test)]
#[path = "message_ops/tests/mod.rs"]
mod tests;

use std::collections::HashSet;

use crate::ica::BridgeEvent;
use crate::model::{Chat, Message};
use crate::windows;
use cpui::{IconName, Ui};

#[derive(Default)]
pub struct Selection {
    ids: HashSet<u64>,
}

impl Selection {
    pub fn active(&self) -> bool {
        !self.ids.is_empty()
    }

    pub fn selected(&self, id: u64) -> bool {
        self.ids.contains(&id)
    }

    pub fn menu(&mut self, ui: &mut Ui<'_>, message: &Message) {
        if !message.system && !self.active() && ui.menu_item("多选").clicked() {
            self.ids.insert(message.id);
        }
    }

    pub fn checkbox(&mut self, ui: &mut Ui<'_>, message: &Message) {
        if !self.active() || message.system {
            return;
        }
        let mut selected = self.selected(message.id);
        let name = format!("选择消息：{} {}", message.author, message.time);
        if ui.checkbox(&mut selected, "").aria_label(name).changed() {
            if selected {
                self.ids.insert(message.id);
            } else {
                self.ids.remove(&message.id);
            }
        }
    }

    fn transcript(&self, messages: &[Message]) -> String {
        let mut text = String::new();
        for m in messages {
            if m.system || !self.selected(m.id) {
                continue;
            }
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&m.author);
            text.push(' ');
            text.push_str(&m.time);
            if m.images.len() > 1 {
                text.push_str(&format!("\n[{} 张图片]", m.images.len()));
            } else if !m.images.is_empty() {
                text.push_str("\n[图片]");
            }
            if let Some(name) = &m.file {
                text.push_str("\n[文件] ");
                text.push_str(name);
            }
            if !m.text.is_empty() {
                text.push('\n');
                text.push_str(&m.text);
            }
        }
        text
    }
}

/// 多选时替换输入框，防止复制或取消操作意外发送草稿。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    let Some(index) = windows::index(chat, ui.window()) else {
        return false;
    };
    let room = &mut chat.rooms[index];
    let selection = &mut room.selection;
    if !selection.active() {
        return false;
    }

    let surface = ui.theme().surface;
    ui.key(("selection", room.id), |ui| {
        ui.row()
            .w_fill()
            .h(60)
            .px(16)
            .gap(10)
            .bg(surface)
            .children(|ui| {
                ui.text(format!("已选 {} 条", selection.ids.len()))
                    .font_medium()
                    .w_fill()
                    .truncate();
                if ui
                    .button("复制所选")
                    .icon(IconName::Copy)
                    .primary()
                    .clicked()
                {
                    let text = selection.transcript(&room.messages);
                    if text.is_empty() {
                        ui.toast("所选消息已不可用").warning();
                    } else {
                        ui.copy_text(text);
                        ui.toast("已复制所选消息");
                    }
                    selection.ids.clear();
                }
                if ui.button("取消多选").ghost().clicked() {
                    selection.ids.clear();
                }
            });
    });
    if !selection.active() {
        ui.request_repaint();
    }
    true
}

pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}

pub fn on_reset(_chat: &mut Chat, _account: usize, _removed: bool) {}
