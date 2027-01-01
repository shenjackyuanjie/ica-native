//! 每个会话保存自己的草稿和编辑器身份，发送只在 Chat 接受后清空。
//!
//! [`Draft`] 随 [`Room`] 长期存在，切换窗口或把房间平移进独立窗都不复制它；只有编辑器响应、
//! 输入法组合等本帧句柄属于当前视图。键盘、工具栏和附件选择只修改原房间的草稿，
//! 真正的普通消息提交由 [`Chat::send_at`] 接受或拒绝，失败时保留正文、附件与重试锁。
mod attachment;
pub mod drafts;
pub mod faces;
pub mod mention_search;
mod mentions;
mod preview;
mod spacing;
pub mod stickers;
#[cfg(test)]
mod tests;
mod toolbar;

use std::path::Path;
use std::sync::Arc;

use crate::ica::types::message::Mention;
use crate::model::{Chat, Message, Picture, Room};
use attachment::Attachments;
use cpui::{IconName, Key, KeyCode, Mods, Response, Shortcut, Ui};

pub use faces::Favorites;
pub use ica_config::cpui::SendKey;
pub use mentions::mention;

cpui::actions! {
    enum WindowAction {
        PasteImage = "chat-paste-image",
    }
}

pub fn window_keymap() -> cpui::Keymap {
    let keymap = cpui::Keymap::new().bind("mod-v", WindowAction::PasteImage);
    if cfg!(target_vendor = "apple") {
        keymap
    } else {
        keymap.bind("shift-insert", WindowAction::PasteImage)
    }
}

/// 发送快捷键与 CPUI 修饰键的匹配规则；纯枚举已迁入 `ica_config::cpui`。
pub trait SendKeyExt {
    fn matches(self, mods: Mods) -> bool;
}

impl SendKeyExt for SendKey {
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

/// 编辑重发指向的原消息：`local_id` 用于在当前房间定位展示行，`remote_id` 是更新协议消息的键。
/// `sending` 在提交在途时锁住再次发送与取消，结果返回后再由消息操作流程解除并决定清空或保留草稿。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editing {
    pub local_id: u64,
    pub remote_id: String,
    pub source_version: u64,
    pub has_original_images: bool,
    pub sending: bool,
}

/// 一个会话的未发送输入。正文、附件、@ 标签和超级表情意图可随草稿恢复；
/// `editor`、输入法组合、文件选择与编辑目标依赖当前窗口或原消息，不能直接搬到另一次编辑。
/// `retry` 是防止一次失败提交在按键仍按住时反复重发的门闩，正文变化或手动重试后解除。
#[derive(Default)]
pub struct Draft {
    pub text: String,
    pub editing: Option<Editing>,
    attachments: Attachments,
    tags: mentions::Tags,
    queued_mention: Option<Mention>,
    /// 表情面板插入的超级表情：编号与当时写入的标记文本。
    /// 只有正文仍是这条标记才算显式发送；改动或手打后按普通文本处理。
    lottie: Option<(u32, String)>,
    editor: Option<Response>,
    composing: bool,
    picking: bool,
    // CPUI 0.3 不报告 key-up/repeat。失败后相同草稿只能手动重试或修改后再按回车。
    retry: bool,
}

impl Draft {
    /// 跨会话平移前清掉只属于原房间的编辑/输入法状态，保留正文、附件与提及。
    pub fn prepare_carry(&mut self) {
        self.editing = None;
        self.editor = None;
        self.composing = false;
        self.picking = false;
    }

    /// 判断是否没有可保留的输入：正文、附件、编辑目标、排队提及和输入中状态都计入。
    ///
    /// 仅作为空草稿门禁，不把房间的引用/答复或超级表情缓存单独算作内容；调用方如需检查引用须另查。
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
            && self.editing.is_none()
            && self.attachments.is_empty()
            && !self.composing
            && !self.picking
            && self.queued_mention.is_none()
    }

    /// 同时清空图片、普通文件、由正文派生的 @ 标签和显式超级表情意图，不修改正文或编辑目标。
    pub fn clear_attachments(&mut self) {
        self.tags = Default::default();
        self.attachments = Attachments::default();
        self.lottie = None;
    }

    pub fn message_parts(&self) -> Message {
        self.message()
    }

    pub fn set_manual_retry(&mut self, required: bool) {
        self.retry = required;
    }

    /// 记下从表情面板插入的超级表情；标记文本已经替换进正文。
    pub fn insert_super_face(&mut self, face_id: u32, marker: String) {
        self.lottie = Some((face_id, marker));
    }

    /// 当前有效的超级表情意图：编号与面板插入的标记文本。
    /// 正文改动后不再是那条标记，就没有意图，按普通文本发送。
    pub fn super_face_intent(&self) -> Option<(u32, &str)> {
        let (face_id, marker) = self.lottie.as_ref()?;
        (marker == &self.text).then_some((*face_id, marker.as_str()))
    }

    /// 恢复草稿时写回超级表情意图：正文仍是同一条合法标记且编号对得上才生效。
    pub fn restore_super_face(&mut self, face_id: u32, marker: String) {
        if marker == self.text
            && crate::chat::superface::parse(&marker)
                .is_some_and(|face| u32::from(face.face_id) == face_id)
        {
            self.lottie = Some((face_id, marker));
        }
    }

    /// 正文本身就是一条整串合法的超级表情标记时（由已渲染的超级表情复制而来，
    /// 或发送结果不确定后由待核副本恢复），记为显式超级表情，重发仍走表情通道。
    pub fn mark_super_face(&mut self) -> bool {
        let Some(face) = crate::chat::superface::parse(&self.text) else {
            return false;
        };
        self.lottie = Some((u32::from(face.face_id), self.text.clone()));
        true
    }

    /// 正文仍是面板插入的那条标记时才按真实超级表情发送。
    fn super_face(&self) -> bool {
        self.super_face_intent().is_some()
    }

    #[cfg(test)]
    pub fn restore(&mut self, text: String, images: Vec<Picture>) -> bool {
        self.restore_with_mentions(text, images, vec![])
    }

    pub fn restore_with_mentions(
        &mut self,
        text: String,
        images: Vec<Picture>,
        mentions: Vec<Mention>,
    ) -> bool {
        self.restore_with_attachments(text, images, None, mentions)
    }

    /// 尝试把失败发送或持久化的内容恢复进空草稿，成功才整体写入正文、附件与提及。
    ///
    /// 已有任何输入、同时带普通文件和图片、或任一图片校验/容量失败时不改动草稿。
    /// 恢复来源不被当作面板选择：清掉旧超级表情意图并置 `retry`，需要调用方核实来源后显式标记
    /// 或等待用户修改、手动重试，不能在按住回车时自动重发。
    pub fn restore_with_attachments(
        &mut self,
        text: String,
        images: Vec<Picture>,
        file: Option<crate::model::PendingFile>,
        mentions: Vec<Mention>,
    ) -> bool {
        if !self.is_empty()
            || (file.is_some() && !images.is_empty())
            || !self.attachments.restore(images)
        {
            return false;
        }
        self.attachments.file = file;
        self.tags = mentions::Tags::restored(&text, mentions);
        self.text = text;
        // 正文来自恢复流程而不是面板选择：清掉旧意图，由真实来源决定是否重新标记。
        self.lottie = None;
        self.retry = true;
        true
    }

    fn attached(&mut self, ui: &mut Ui<'_>, result: Result<(), &'static str>) {
        if let Err(error) = result {
            ui.toast(error).warning();
        } else {
            self.retry = false;
        }
    }

    fn paste_image(&mut self, ui: &mut Ui<'_>) -> bool {
        let Some(image) = ui.clipboard_image() else {
            return false;
        };
        let result = self
            .attachments
            .append(std::iter::once(Ok(image.into_png().into())));
        self.attached(ui, result);
        true
    }

    /// 复制消息到编辑区：先在一个空附件表里装配，成功后才整体替换正文、附件与编辑态。
    /// 失败时原草稿原样保留，不会出现"改了正文却留下旧附件"的中间状态。
    /// 图片沿用草稿内存预算；实际发送大小在压缩、组装图文后检查。
    pub fn copy_from(
        &mut self,
        text: String,
        pictures: &[Picture],
        file: Option<&Path>,
        auto_detect: bool,
    ) -> Result<usize, &'static str> {
        if !self.is_empty() {
            return Err("编辑区已有草稿，请先发送或清空后再复制");
        }
        let mut attachments = Attachments::default();
        // 复制来的图沿用原图的表情属性，不再按尺寸猜。
        let batch: Vec<(Arc<[u8]>, bool)> = pictures
            .iter()
            .filter_map(|picture| picture.bytes.clone().map(|bytes| (bytes, picture.sticker)))
            .collect();
        let count = batch.len();
        if !batch.is_empty() {
            attachments.append_copies(batch.into_iter())?;
        }
        if let Some(path) = file {
            attachments.load(&[path.to_path_buf()], false, auto_detect)?;
        }
        self.text = text;
        self.attachments = attachments;
        self.editing = None;
        self.tags = Default::default();
        self.retry = false;
        // 清掉上一份草稿可能留下的超级表情意图；复制本身不凭正文形状升级，
        // 由复制来源在成功后显式调用 mark_super_face。
        self.lottie = None;
        Ok(count)
    }

    fn sendable(&self) -> bool {
        !self.composing
            && !self.picking
            && self.queued_mention.is_none()
            && !self.editing.as_ref().is_some_and(|e| e.sending)
            && (!self.attachments.is_empty()
                || !self.text.trim().is_empty()
                || self.editing.as_ref().is_some_and(|e| e.has_original_images))
    }

    pub fn composing(&self) -> bool {
        self.composing
    }

    pub fn edit_in_flight(&self) -> bool {
        self.editing.as_ref().is_some_and(|edit| edit.sending)
    }

    fn cancel_edit(&mut self) {
        self.editing = None;
        self.text.clear();
        self.clear_attachments();
        self.set_manual_retry(false);
    }

    fn message(&self) -> Message {
        Message {
            text: self.text.clone(),
            images: self
                .attachments
                .images
                .iter()
                .map(|p| {
                    let mut picture = Picture::local(p.bytes.clone());
                    // 发送语义只由来源决定：文件选择器的小 GIF 依然是普通图片，
                    // 贴图库与复制来的表情图才带表情标记。
                    picture.sticker = p.as_sticker;
                    picture
                })
                .collect(),
            file: self.attachments.file.as_ref().map(|f| f.name.clone()),
            pending_file: self.attachments.file.clone(),
            mentions: self.tags.outgoing(&self.text),
            super_face: self.super_face(),
            ..Default::default()
        }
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
            room.reply = Some(message.as_reference());
        }
    } else {
        room.reply = room.messages[index + 1..]
            .iter()
            .find(|m| !m.system)
            .map(Message::as_reference);
    }
}

/// 只在输入框仍有键盘焦点时、在多行编辑器处理前消费发送组合。
fn keyboard(ui: &mut Ui<'_>, room: &mut Room, send_key: SendKey, edit_mode: Option<bool>) -> bool {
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
            .map_or(
                Mods {
                    ctrl: input.command,
                    shift: input.shift,
                    ..Default::default()
                },
                |s| s.mods,
            );
        // 其余组合原样交给 textarea，保留多行选区、光标和撤销。
        return send_key.matches(mods) && ui.take_key(Key::Enter) && !room.draft.retry;
    }
    if !blocked {
        if room.draft.editing.is_some()
            && ui.key_pressed_on(&editor, Key::Escape)
            && ui.take_key(Key::Escape)
        {
            if !room.draft.edit_in_flight() {
                room.draft.cancel_edit();
                room.reply = None;
            }
            return false;
        }
        if room.draft.is_empty()
            && room.reply.is_none()
            && ui.key_pressed_on(&editor, Key::Up)
            && !ui.input().command
            && !ui.input().shift
            && !ui
                .input()
                .shortcuts
                .iter()
                .any(|s| s.key == KeyCode::Named(Key::Up) && s.mods.alt)
            && let Some(online) = edit_mode
            && let Some(msg_id) = room
                .messages
                .iter()
                .rev()
                .find(|m| crate::chat::message_ops::editable_source(m, online))
                .map(|m| m.id)
        {
            if ui.take_key(Key::Up)
                && let Err(reason) = crate::chat::message_ops::begin_edit_room(room, msg_id, online)
            {
                ui.toast(reason).warning();
            }
            return false;
        }
        room.draft.tags.erase(ui, &editor);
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
        + if room.draft.editing.is_some() {
            38.0
        } else {
            0.0
        }
        + if room.reply.is_some() { 40.0 } else { 0.0 }
        + if room.draft.attachments.is_empty() {
            0.0
        } else {
            56.0
        }
}

/// 绘制并驱动当前窗口对应房间的输入区：首次显示时读回草稿，处理输入法、粘贴、附件与工具栏。
///
/// 键盘和按钮只产生候选发送，绘制结束后须窗口聚焦且草稿可发送才提交；普通消息只有在
/// [`Chat::send_at`] 接受后才清空正文、标签、附件与表情意图，拒绝则保持内容并要求手动重试。
/// 编辑重发交给消息操作流程维护在途锁。末尾按最终草稿刷新落盘副本，已发送或手动清空即删除。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    let Some(index) = crate::app::windows::index(chat, ui.window()) else {
        return;
    };
    let id = chat.rooms[index].id;
    let offline = chat.bridge.is_none();
    let can_paste_to_window = !chat.is_read_only() && !chat.rooms[index].lookup.is_open();
    if !offline && chat.rooms[index].account == 0 {
        ui.column().fill().p(16).children(|ui| {
            ui.text(tr.waiting_for_chat).muted();
        });
        return;
    }
    // 首次显示某个会话的输入区时先读回上次退出前的草稿。
    let main_window = ui.window() == cpui::Window::MAIN;
    drafts::open_window(chat, index, main_window);
    let mode = chat.send_key;
    let auto_detect_type = !chat.preferences.committed_reading().disable_type_detection;
    let file_upload_limit = chat
        .preferences
        .committed_reading()
        .chat_file_upload_limit_bytes();
    // 发送取已保存设置：未保存的偏好草稿不能改变已发出的正文格式。
    let pangu_send = chat.preferences.committed_reading().pangu_send;
    let mut focus = std::mem::take(crate::app::windows::focus(chat, ui.window()));
    let edit_mode = crate::chat::message_ops::edit_mode(chat, &chat.rooms[index]).ok();
    let room = &mut chat.rooms[index];
    let editing = room.draft.editing.is_some();
    let sending = room.draft.edit_in_flight();
    let mut received = false;
    if !sending
        && let Some(result) =
            room.draft
                .attachments
                .incoming(ui, id, auto_detect_type, editing, file_upload_limit)
    {
        room.draft.attached(ui, result);
        focus = true;
        received = true;
    }
    let mut send =
        !sending && !room.draft.picking && keyboard(ui, room, mode, edit_mode) && !received;
    let edit_started_with_up = !editing && room.draft.editing.is_some();
    let theme = ui.theme();
    let colors = chat.preferences.colors(theme);
    ui.key(("composer", id), |ui| {
        ui.column().fill().px(16).py(10).children(|ui| {
            ui.column()
                .fill()
                .px(12)
                .py(9)
                .gap(6)
                .rounded_lg()
                .disabled(sending)
                .bg(colors.input)
                .bordered()
                .focus_within(|s| s.border(1, theme.accent).ring(2, theme.ring))
                .children(|ui| {
                    let room = &mut chat.rooms[index];
                    focus |= previews(ui, room, &mut chat.favorites);
                    let draft = &mut room.draft;
                    let editor = ui.key("editor", |ui| {
                        let mut field = ui
                            .textarea(&mut draft.text)
                            .unframed()
                            .aria_label(tr.composer_input_aria)
                            .placeholder(tr.composer_placeholder)
                            .w_fill()
                            .h_fill();
                        for (span, _) in &draft.tags.spans {
                            field = field.highlight(span.clone(), theme.accent.alpha(0.18));
                        }
                        field.response()
                    });
                    draft.editor = Some(editor);
                    if sending {
                        return;
                    }
                    if edit_started_with_up {
                        // 编辑器同步完原消息后再移动光标，不覆盖后续手动移动。
                        let end = draft.text.len();
                        ui.select_text(&editor, end..end);
                    }
                    draft.tags.sync(&draft.text);
                    draft.composing = editor.focused() && !ui.input().preedit.is_empty();
                    if editor.changed() {
                        draft.retry = false;
                    }
                    if editor.pasted() && draft.paste_image(ui) {
                        send = false;
                    }
                    if !draft.composing
                        && let Some(mention) = draft.queued_mention.take()
                    {
                        mentions::insert(ui, &editor, draft, mention);
                        send = false;
                    }
                    let (requested, restore_focus, menu_open) =
                        toolbar::show(ui, chat, index, editor);
                    focus |= restore_focus;
                    send = (send || requested) && !restore_focus && !received;
                    // 已聚焦的输入框只走 CPUI 自带的 pasted()。窗口回退仅接收未被其他
                    // 编辑控件或模态框处理的纯图片粘贴，普通文本始终留给框架。
                    let draft = &mut chat.rooms[index].draft;
                    if can_paste_to_window
                        && !editor.focused()
                        && !editor.pasted()
                        && !menu_open
                        && !draft.picking
                        && !draft.editing.as_ref().is_some_and(|edit| edit.sending)
                        && ui.window_focused()
                        && ui.input().text.is_empty()
                        && ui.input().preedit.is_empty()
                        && ui.input().shortcuts.len() == 1
                        && !ui.input().pressed
                        && !ui.input().released
                        && !ui.input().secondary
                        && ui.action(WindowAction::PasteImage)
                        && draft.paste_image(ui)
                    {
                        focus = true;
                        send = false;
                    }
                    if focus || send {
                        ui.focus(&editor);
                    }
                });
        });
    });
    let room = &chat.rooms[index];
    if send && ui.window_focused() && room.draft.sendable() {
        if room.draft.editing.is_some() {
            crate::chat::message_ops::submit_edit(ui, chat, index);
        } else {
            let message = spacing::outgoing(room.draft.message(), pangu_send);
            let accepted = chat.send_at(index, message);
            if !accepted {
                ui.toast(chat.status.clone()).warning();
            }
            let draft = &mut chat.rooms[index].draft;
            draft.retry = !accepted;
            if accepted {
                draft.text.clear();
                draft.tags = Default::default();
                draft.attachments = Attachments::default();
                draft.lottie = None;
            }
        }
        ui.request_repaint();
    }
    // 绘制和发送处理之后再检查草稿：发送成功或手动清空会立即删掉落盘副本。
    drafts::edited_window(ui, chat, index, main_window);
}

fn previews(ui: &mut Ui<'_>, room: &mut Room, favorites: &mut Favorites) -> bool {
    let tr = crate::app::i18n::text(ui);
    let mut focus = false;
    let accent = ui.theme().accent;
    if let Some(editing) = &room.draft.editing {
        let label = if editing.sending {
            tr.composer_edit_sending
        } else {
            tr.composer_edit_hint
        };
        let sending = editing.sending;
        ui.row()
            .w_fill()
            .h(32)
            .px(8)
            .gap(8)
            .items_center()
            .bg(accent.alpha(0.12))
            .rounded_md()
            .children(|ui| {
                ui.icon(IconName::Edit).text_color(accent);
                ui.text(label).w_fill().truncate().text_sm();
                if !sending && toolbar::icon(ui, IconName::Close, tr.composer_cancel_edit).clicked()
                {
                    focus = true;
                }
            });
        if focus {
            room.draft.cancel_edit();
            room.reply = None;
        }
    }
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
                    reply.file.as_deref().unwrap_or(tr.image)
                } else {
                    &reply.text
                };
                let body = crate::chat::history::readable(body);
                let preview: String = body.chars().take(160).collect();
                ui.text(format_args!(
                    "{}：{}",
                    reply.author,
                    preview.replace(['\r', '\n'], " ")
                ))
                .w_fill()
                .truncate()
                .text_sm();
                focus = toolbar::icon(ui, IconName::Close, tr.composer_cancel_reply).clicked();
            });
        if focus {
            room.reply = None;
        }
    }
    focus |= preview::show(ui, room.id, &mut room.draft, favorites, room.account);
    focus
}
