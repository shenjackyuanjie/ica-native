//! 每个会话保存自己的草稿和编辑器身份，发送只在 Chat 接受后清空。
mod attachment;
#[cfg(test)]
#[path = "composer/tests/mod.rs"]
mod tests;
mod toolbar;

use crate::model::{Chat, Message, Room};
use attachment::Attachment;
use cpui::{IconName, Key, KeyCode, Mods, Response, Shortcut, Ui};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SendKey {
    #[default]
    Enter,
    CtrlEnter,
    ShiftEnter,
}

impl SendKey {
    fn matches(self, mods: Mods) -> bool {
        if mods.alt || mods.cmd {
            return false;
        }
        match self {
            Self::Enter => !mods.ctrl && !mods.shift,
            Self::CtrlEnter => mods.ctrl,
            Self::ShiftEnter => !mods.ctrl && mods.shift,
        }
    }
}

#[derive(Default)]
pub struct Draft {
    pub text: String,
    attachment: Option<Attachment>,
    editor: Option<Response>,
    composing: bool,
    // CPUI 0.3 不报告 key-up/repeat。失败后相同草稿只能手动重试或修改后再按回车。
    retry: bool,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.attachment.is_none() && !self.composing
    }

    pub fn restore(&mut self, text: String, image: Option<Vec<u8>>) -> bool {
        if !self.is_empty() {
            return false;
        }
        let Ok(attachment) = image.map(Attachment::picture).transpose() else {
            return false;
        };
        self.text = text;
        self.attachment = attachment;
        self.retry = true;
        true
    }

    fn attach(&mut self, ui: &mut Ui<'_>, item: Result<Attachment, &'static str>) {
        match item {
            Ok(attachment) if self.attachment.is_none() => {
                self.attachment = Some(attachment);
                self.retry = false;
            }
            Ok(_) => {
                ui.toast("请先移除当前附件").warning();
            }
            Err(error) => {
                ui.toast(error).warning();
            }
        }
    }

    fn sendable(&self) -> bool {
        !self.composing && (self.attachment.is_some() || !self.text.trim().is_empty())
    }

    fn message(&self) -> Message {
        let mut message = Message {
            text: self.text.clone(),
            ..Default::default()
        };
        match &self.attachment {
            Some(Attachment::Picture { bytes, .. }) => message.image = Some(bytes.clone()),
            Some(Attachment::File(name)) => message.file = Some(name.clone()),
            None => {}
        }
        message
    }
}

fn move_reply(room: &mut Room, older: bool) {
    let index = if let Some(reply) = &room.reply {
        let Some(index) = room.messages.iter().rposition(|m| m.id == reply.id) else {
            return;
        };
        index
    } else if older {
        room.messages.len()
    } else {
        return;
    };
    if older {
        if let Some(message) = room.messages[..index].iter().rev().find(|m| !m.system) {
            room.reply = Some(message.clone());
        }
    } else {
        room.reply = room.messages[index + 1..]
            .iter()
            .find(|m| !m.system)
            .cloned();
    }
}

/// 只在输入框仍有键盘焦点时、在多行编辑器处理前消费发送组合。
fn keyboard(ui: &mut Ui<'_>, room: &mut Room, send_key: SendKey) -> bool {
    let Some(editor) = room.draft.editor else {
        return false;
    };
    // CPUI 将 IME 提交并入 text，并在同一帧清空 preedit。不能仅判断当前 preedit。
    let blocked = room.draft.composing
        || !ui.input().preedit.is_empty()
        || !ui.input().text.is_empty()
        || !ui.window_focused();
    if ui.key_pressed_on(&editor, Key::Enter) {
        if blocked {
            ui.take_key(Key::Enter);
            return false;
        }
        let input = ui.input();
        let mods = input
            .shortcuts
            .iter()
            .find(|s| s.key == KeyCode::Named(Key::Enter))
            .map(|s| s.mods)
            .unwrap_or(Mods {
                ctrl: input.command,
                shift: input.shift,
                ..Default::default()
            });
        // 其余组合原样交给 textarea，保留多行选区、光标和撤销。
        return send_key.matches(mods) && ui.take_key(Key::Enter) && !room.draft.retry;
    }
    if !blocked {
        for key in [Key::Up, Key::Down] {
            if ui.key_pressed_on(&editor, key)
                && ui.input().shortcuts.contains(&Shortcut::new(key).ctrl())
            {
                ui.take_key(key);
                move_reply(room, key == Key::Up);
            }
        }
    }
    false
}

pub fn height(room: &Room) -> f32 {
    let extra_rows = room.draft.text.lines().take(5).count().saturating_sub(2);
    134.0
        + extra_rows as f32 * 20.0
        + if room.reply.is_some() { 40.0 } else { 0.0 }
        + if room.draft.attachment.is_some() {
            48.0
        } else {
            0.0
        }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(index) = crate::windows::index(chat, ui.window()) else {
        return;
    };
    let id = chat.rooms[index].id;
    let offline = chat.bridge.is_none();
    if !offline && chat.rooms[index].account == 0 {
        ui.column().fill().p(16).children(|ui| {
            ui.text("等待连接到会话…").muted();
        });
        return;
    }
    let mode = chat.send_key;
    let mut focus = std::mem::take(crate::windows::focus(chat, ui.window()));
    let room = &mut chat.rooms[index];
    let mut send = keyboard(ui, room, mode);
    if let Some(item) = attachment::incoming(ui, id, offline) {
        room.draft.attach(ui, item);
        focus = true;
        send = false;
    }
    let theme = ui.theme();
    ui.key(("composer", id), |ui| {
        ui.column().fill().px(16).py(10).children(|ui| {
            ui.column()
                .fill()
                .px(12)
                .py(9)
                .gap(6)
                .rounded_lg()
                .bordered()
                .focus_within(|s| s.border(1, theme.accent).ring(2, theme.ring))
                .children(|ui| {
                    focus |= previews(ui, room);
                    let draft = &mut room.draft;
                    let editor = ui.key("editor", |ui| {
                        ui.textarea(&mut draft.text)
                            .unframed()
                            .aria_label("消息输入框")
                            .placeholder("输入消息…")
                            .w_fill()
                            .h_fill()
                            .response()
                    });
                    draft.editor = Some(editor);
                    draft.composing = editor.focused() && !ui.input().preedit.is_empty();
                    if editor.changed() {
                        draft.retry = false;
                    }
                    if editor.pasted()
                        && let Some(image) = ui.clipboard_image()
                    {
                        draft.attach(ui, Attachment::picture(image.into_png()));
                        send = false;
                    }
                    send |= toolbar::show(ui, room, offline, &mut chat.send_key, editor);
                    if focus || send {
                        ui.focus(&editor);
                    }
                });
        });
    });
    if send && ui.window_focused() && room.draft.sendable() {
        let message = room.draft.message();
        let accepted = chat.send_at(index, message);
        let draft = &mut chat.rooms[index].draft;
        draft.retry = !accepted;
        if accepted {
            draft.text.clear();
            draft.attachment = None;
        }
        ui.request_repaint();
    }
}

fn previews(ui: &mut Ui<'_>, room: &mut Room) -> bool {
    let mut focus = false;
    let accent = ui.theme().accent;
    if let Some(reply) = &room.reply {
        ui.row()
            .w_fill()
            .h(34)
            .px(6)
            .gap(8)
            .items_center()
            .bg_muted()
            .rounded_md()
            .children(|ui| {
                ui.icon(IconName::Quote).text_color(accent);
                let body = if reply.text.is_empty() {
                    reply.file.as_deref().unwrap_or("[图片]")
                } else {
                    &reply.text
                };
                let preview: String = body.chars().take(160).collect();
                ui.text(format_args!(
                    "{}：{}",
                    reply.author,
                    preview.replace(['\r', '\n'], " ")
                ))
                .w_fill()
                .truncate()
                .text_sm();
                focus = toolbar::icon(ui, IconName::Close, "取消回复").clicked();
            });
        if focus {
            room.reply = None;
        }
    }
    if let Some(item) = &room.draft.attachment {
        let mut remove = false;
        ui.row()
            .w_fill()
            .h(42)
            .px(6)
            .gap(8)
            .items_center()
            .bg_muted()
            .rounded_md()
            .children(|ui| {
                match item {
                    Attachment::Picture { preview, label, .. } => {
                        let (w, h) = preview.size();
                        let scale = 34.0 / w.max(h) as f32;
                        ui.image(preview)
                            .size(w as f32 * scale, h as f32 * scale)
                            .alt("待发送图片");
                        ui.text(label).text_sm().truncate().w_fill();
                    }
                    Attachment::File(name) => {
                        ui.icon(IconName::File).text_color(accent);
                        ui.text(name).text_sm().truncate().w_fill();
                    }
                }
                remove = toolbar::icon(ui, IconName::Close, "移除附件").clicked();
            });
        if remove {
            room.draft.attachment = None;
            room.draft.retry = false;
            focus = true;
        }
    }
    focus
}
