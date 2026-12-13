//! 卡片只记录操作；列表结束后再按触发窗口与消息处理，避免编辑错会话。

use super::{content, media};
use crate::{
    composer, directory,
    message_ops::Selection,
    model::{Chat, Message},
    windows,
};
use cpui::{IconName, Response, Ui};

pub enum Action {
    Reply,
    LocateQuote,
    OpenForward,
    Mention,
    Profile(i64),
    Favorite(usize),
}

pub struct Actions<'a> {
    pub message: &'a Message,
    pub selection: &'a mut Selection,
    pub group: bool,
    pub hide_images: bool,
    pub pending: Option<Action>,
}

impl Actions<'_> {
    pub fn member(&self) -> bool {
        self.group && self.message.sender_id > 1
    }

    pub fn more(&mut self, ui: &mut Ui<'_>) {
        let more = ui
            .button("消息操作")
            .small()
            .ghost()
            .icon(IconName::More)
            .icon_only()
            .tooltip("消息操作")
            .response();
        ui.dropdown_menu(&more).children(|ui| self.menu(ui, None));
    }

    pub fn context(&mut self, ui: &mut Ui<'_>, target: &Response, slot: Option<usize>) {
        ui.context_menu(target).children(|ui| self.menu(ui, slot));
    }

    fn menu(&mut self, ui: &mut Ui<'_>, slot: Option<usize>) {
        let msg = self.message;
        if ui.menu_item("回复").icon(IconName::Undo).clicked() {
            self.pending = Some(Action::Reply);
        }
        if self.member() {
            if !msg.mine && ui.menu_item("@ 发言人").clicked() {
                self.pending = Some(Action::Mention);
            }
            if ui.menu_item("成员资料").clicked() {
                self.pending = Some(Action::Profile(msg.sender_id));
            }
        }
        if !msg.text.is_empty() && ui.menu_item("复制文本").icon(IconName::Copy).clicked() {
            ui.copy_text(content::readable(&msg.text));
            ui.toast("已复制文本");
        }
        if !self.hide_images
            && let Some(slot) = slot.or_else(|| (msg.images.len() == 1).then_some(0))
            && let Some(bytes) = msg.images.get(slot).and_then(|p| p.bytes.as_deref())
        {
            if ui.menu_item("复制图片").icon(IconName::Image).clicked() {
                media::copy(ui, bytes);
            }
            if ui.menu_item("收藏表情").clicked() {
                self.pending = Some(Action::Favorite(slot));
            }
        }
        if let Some(file) = &msg.file
            && ui.menu_item("复制文件名").icon(IconName::File).clicked()
        {
            ui.copy_text(file);
            ui.toast("已复制文件名");
        }
        self.selection.menu(ui, msg);
    }
}

pub fn handle(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, row: usize, action: Action) {
    let room = &mut chat.rooms[index];
    let msg = &room.messages[row];
    match action {
        Action::Reply => {
            room.reply = Some(msg.as_reference());
            *windows::focus(chat, ui.window()) = true;
        }
        Action::OpenForward => {
            let message_id = msg.id;
            crate::forward::open(chat, ui.window(), index, message_id);
        }
        Action::LocateQuote => {
            if let Some(remote) = msg.quote_id.as_deref().filter(|s| !s.is_empty())
                && let Some(original) = room
                    .messages
                    .iter()
                    .find(|item| item.remote_id == remote && !item.system && !item.hidden)
            {
                chat.history.jump_to_message(room.id, original.id);
                ui.request_repaint();
            } else {
                ui.toast("原消息未加载或已不可见");
            }
        }
        Action::Mention => {
            let (sender, name) = (msg.sender_id, msg.author.clone());
            composer::mention(chat, ui, sender, &name);
        }
        Action::Profile(user) => directory::profile(ui, chat, index, user),
        Action::Favorite(slot) => {
            if let Some(bytes) = msg.images.get(slot).and_then(|pic| pic.bytes.clone()) {
                let result = chat.favorites.add(room.account, bytes);
                ui.toast(result.err().unwrap_or("已收藏表情"));
            }
        }
    }
}
