//! 卡片只记录操作；列表结束后再按触发窗口与消息处理，避免编辑错会话。

use crate::history::{content, media};
use crate::{
    composer, directory, lookup, message_ops,
    model::{Chat, Message},
    transfers, voice, windows,
};
use cpui::{FileDialog, IconName, Response, Ui};

pub enum Action {
    Reply,
    LocateQuote,
    OpenForward,
    Mention,
    Profile(i64),
    Favorite(usize),
    SaveImage(usize),
    CopyDraft,
    EditResend,
    PlusOne,
    Forward,
    Recall,
    DelayRecall(u64),
    Delete,
    Hide,
    Reveal,
    React,
    ToggleReaction(String, u8),
    Renew,
    ViewSource,
    Poke(i64),
    SenderHistory(i64, String),
    MarkUnread,
    PlayVoice(String),
    DownloadFile(usize),
    SaveFileAs(usize),
    OpenVideo(usize),
    SetEssence(bool),
}

pub struct Actions<'a> {
    pub message: &'a Message,
    pub selection: &'a mut message_ops::Selection,
    pub group: bool,
    pub hide_images: bool,
    pub preview: bool,
    pub pending: Option<Action>,
}

impl Actions<'_> {
    pub fn member(&self) -> bool {
        self.group && self.message.sender_id > 1
    }

    pub fn more(&mut self, ui: &mut Ui<'_>) {
        if self.preview {
            return;
        }
        let more = ui
            .button("消息操作")
            .small()
            .ghost()
            .icon(IconName::More)
            .icon_only()
            .tooltip(format_args!(
                "{} · {} · 消息操作",
                self.message.author, self.message.time
            ))
            .response();
        ui.dropdown_menu(&more).children(|ui| self.menu(ui, None));
    }

    pub fn context(&mut self, ui: &mut Ui<'_>, target: &Response, slot: Option<usize>) {
        if !self.preview {
            ui.context_menu(target).children(|ui| self.menu(ui, slot));
        }
    }

    /// 发言人头像的右键：只给成员相关操作，绝不混入正文菜单。
    pub fn member_menu(&mut self, ui: &mut Ui<'_>, target: &Response) {
        if !self.member() {
            return;
        }
        ui.context_menu(target).children(|ui| self.member_items(ui));
    }

    fn member_items(&mut self, ui: &mut Ui<'_>) {
        let msg = self.message;
        if ui.menu_item("成员资料").clicked() {
            self.pending = Some(Action::Profile(msg.sender_id));
        }
        if !msg.mine {
            if ui.menu_item("@ 发言人").clicked() {
                self.pending = Some(Action::Mention);
            }
            if ui.menu_item("戳一戳").clicked() {
                self.pending = Some(Action::Poke(msg.sender_id));
            }
        }
        if ui.menu_item("TA 的发言记录").clicked() {
            self.pending = Some(Action::SenderHistory(msg.sender_id, msg.author.clone()));
        }
        ui.menu_separator();
        if ui.menu_item("复制昵称").clicked() {
            ui.copy_text(&msg.author);
            ui.toast("已复制昵称");
        }
        if ui.menu_item("复制 QQ 号").clicked() {
            ui.copy_text(msg.sender_id.to_string());
            ui.toast("已复制 QQ 号");
        }
        if ui.menu_item("复制头像地址").clicked() {
            ui.copy_text(directory::avatar_url(msg.sender_id, false));
            ui.toast("已复制头像地址");
        }
    }

    fn menu(&mut self, ui: &mut Ui<'_>, slot: Option<usize>) {
        let msg = self.message;
        if ui.menu_item("回复").icon(IconName::Undo).clicked() {
            self.pending = Some(Action::Reply);
        }
        if ui.menu_item("+1").clicked() {
            self.pending = Some(Action::PlusOne);
        }
        if ui.menu_item("转发").icon(IconName::Share).clicked() {
            self.pending = Some(Action::Forward);
        }
        if ui.menu_item("表情回应").icon(IconName::Smile).clicked() {
            self.pending = Some(Action::React);
        }
        if !msg.text.is_empty() && ui.menu_item("复制到编辑区").icon(IconName::Edit).clicked()
        {
            self.pending = Some(Action::CopyDraft);
        }
        if msg.mine && !msg.system && ui.menu_item("编辑重发").clicked() {
            self.pending = Some(Action::EditResend);
        }
        if self.member() {
            if !msg.mine && ui.menu_item("@ 发言人").clicked() {
                self.pending = Some(Action::Mention);
            }
            if !msg.mine && ui.menu_item("戳一戳").clicked() {
                self.pending = Some(Action::Poke(msg.sender_id));
            }
            if ui.menu_item("成员资料").clicked() {
                self.pending = Some(Action::Profile(msg.sender_id));
            }
            if ui.menu_item("TA 的发言记录").clicked() {
                self.pending = Some(Action::SenderHistory(msg.sender_id, msg.author.clone()));
            }
        } else if !msg.mine && msg.sender_id > 1 {
            if ui.menu_item("戳一戳").clicked() {
                self.pending = Some(Action::Poke(msg.sender_id));
            }
            if ui.menu_item("TA 的发言记录").clicked() {
                self.pending = Some(Action::SenderHistory(msg.sender_id, msg.author.clone()));
            }
        }
        ui.menu_separator();
        if !msg.text.is_empty() && ui.menu_item("复制文本").icon(IconName::Copy).clicked() {
            ui.copy_text(content::readable(&msg.text));
            ui.toast("已复制文本");
        }
        if let Some(quote) = &msg.quote
            && ui.menu_item("复制回复原文").clicked()
        {
            ui.copy_text(content::readable(quote));
            ui.toast("已复制回复原文");
        }
        if (!msg.remote_id.is_empty() || msg.id > 0) && ui.menu_item("复制消息 ID").clicked() {
            let id_str = if msg.remote_id.is_empty() {
                msg.id.to_string()
            } else {
                msg.remote_id.clone()
            };
            ui.copy_text(id_str);
            ui.toast("已复制消息 ID");
        }
        if !self.hide_images
            && let Some(slot) = slot.or_else(|| (msg.images.len() == 1).then_some(0))
            && let Some(bytes) = msg.images.get(slot).and_then(|p| p.bytes.as_deref())
        {
            if ui.menu_item("复制图片").icon(IconName::Image).clicked() {
                media::copy(ui, bytes);
            }
            if ui.menu_item("保存图片").icon(IconName::Save).clicked() {
                self.pending = Some(Action::SaveImage(slot));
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
        if !msg.downloads.is_empty() {
            if ui.menu_item("下载附件").icon(IconName::Download).clicked() {
                self.pending = Some(Action::DownloadFile(0));
            }
            if ui.menu_item("附件另存为").icon(IconName::Save).clicked() {
                self.pending = Some(Action::SaveFileAs(0));
            }
            if let Some(url) = msg
                .downloads
                .iter()
                .find(|d| !d.url.is_empty())
                .map(|d| d.url.as_str())
                && ui.menu_item("复制文件地址").icon(IconName::Link).clicked()
            {
                ui.copy_text(url);
                ui.toast("已复制文件地址");
            }
        } else if let Some(url) = msg
            .reply_files
            .iter()
            .find(|f| !f.url.is_empty())
            .map(|f| f.url.as_str())
            && ui
                .menu_item("复制回复文件地址")
                .icon(IconName::Link)
                .clicked()
        {
            ui.copy_text(url);
            ui.toast("已复制文件地址");
        }
        ui.menu_separator();
        if ui
            .menu_item("从此条标为未读")
            .icon(IconName::Mail)
            .clicked()
        {
            self.pending = Some(Action::MarkUnread);
        }
        if !msg.remote_id.is_empty() && ui.menu_item("重新获取").icon(IconName::Refresh).clicked()
        {
            self.pending = Some(Action::Renew);
        }
        if self.group
            && !msg.remote_id.is_empty()
            && ui.menu_item("设为群精华").icon(IconName::Award).clicked()
        {
            self.pending = Some(Action::SetEssence(true));
        }
        if (msg.code.is_some() || msg.raw_msg.is_some() || !msg.text.is_empty())
            && ui.menu_item("查看源码").icon(IconName::Code).clicked()
        {
            self.pending = Some(Action::ViewSource);
        }
        if ui.menu_item("隐藏消息").icon(IconName::EyeOff).clicked() {
            self.pending = Some(Action::Hide);
        }
        if msg.mine {
            if ui.menu_item("撤回消息").icon(IconName::Undo).clicked() {
                self.pending = Some(Action::Recall);
            }
            ui.submenu("延时撤回").icon(IconName::Timer).children(|ui| {
                for (secs, label) in [
                    (10, "10 秒后撤回"),
                    (30, "30 秒后撤回"),
                    (60, "60 秒后撤回"),
                ] {
                    if ui.menu_item(label).clicked() {
                        self.pending = Some(Action::DelayRecall(secs));
                    }
                }
            });
        }
        if ui
            .menu_item("删除消息")
            .icon(IconName::Trash)
            .danger()
            .clicked()
        {
            self.pending = Some(Action::Delete);
        }
        self.selection.menu(ui, msg);
    }
}

pub fn handle(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, row: usize, action: Action) {
    let msg = chat.rooms[index].messages[row].clone();
    match action {
        Action::Reply => {
            chat.rooms[index].reply = Some(msg.as_reference());
            *windows::focus(chat, ui.window()) = true;
        }
        Action::OpenForward => {
            crate::forward::open(chat, ui.window(), index, msg.id);
        }
        Action::LocateQuote => {
            if let Some(remote) = msg.quote_id.as_deref().filter(|s| !s.is_empty())
                && let Some(original) = chat.rooms[index]
                    .messages
                    .iter()
                    .find(|item| item.remote_id == remote && !item.system && !item.hidden)
            {
                chat.history
                    .jump_to_message(chat.rooms[index].id, original.id);
                ui.request_repaint();
            } else {
                ui.toast("原消息未加载或已不可见");
            }
        }
        Action::Mention => {
            composer::mention(chat, ui, msg.sender_id, &msg.author);
        }
        Action::Profile(user) => directory::profile(ui, chat, index, user),
        Action::Favorite(slot) => {
            if let Some(bytes) = msg.images.get(slot).and_then(|pic| pic.bytes.clone()) {
                let account = chat.rooms[index].account;
                let result = chat.favorites.add(account, bytes);
                ui.toast(result.err().unwrap_or("已收藏表情"));
            }
        }
        Action::SaveImage(slot) => {
            if let Some(bytes) = msg.images.get(slot).and_then(|pic| pic.bytes.as_deref()) {
                let ext = match image::guess_format(bytes) {
                    Ok(image::ImageFormat::Png) => "png",
                    Ok(image::ImageFormat::Gif) => "gif",
                    Ok(image::ImageFormat::WebP) => "webp",
                    _ => "jpg",
                };
                let rid = chat.rooms[index].id;
                chat.rooms[index].selection.save_image = Some((msg.id, slot));
                ui.show_file_dialog(
                    ("msg-ops-save-single", rid),
                    FileDialog::save_file()
                        .title("保存图片")
                        .file_name(format!("ica-{}.{ext}", msg.id)),
                );
            }
        }
        Action::CopyDraft => {
            let text = content::readable(&msg.text).into_owned();
            let room = &mut chat.rooms[index];
            room.draft.text = text;
            if let Some(quote_id) = &msg.quote_id
                && let Some(orig) = room
                    .messages
                    .iter()
                    .find(|m| !m.system && !m.hidden && m.remote_id == *quote_id)
            {
                room.reply = Some(orig.as_reference());
            }
            *windows::focus(chat, ui.window()) = true;
            if !msg.images.is_empty() || msg.file.is_some() {
                ui.toast("已复制文字到编辑区（附件请用 +1 或转发）");
            } else {
                ui.toast("已复制到编辑区");
            }
        }
        Action::EditResend => {
            message_ops::begin_edit(chat, index, msg.id);
            *windows::focus(chat, ui.window()) = true;
        }
        Action::PlusOne => {
            message_ops::plus_one(ui, chat, index, msg.id);
        }
        Action::Forward => {
            message_ops::open_forward(chat, index, vec![msg.id], false);
        }
        Action::Recall => {
            message_ops::request_recall_one(chat, index, msg.id);
        }
        Action::DelayRecall(secs) => {
            message_ops::schedule_recall(ui, chat, index, msg.id, secs);
        }
        Action::Delete => {
            message_ops::request_delete_one(chat, index, msg.id);
        }
        Action::Hide => {
            message_ops::set_hidden(ui, chat, index, msg.id, true);
        }
        Action::Reveal => {
            message_ops::set_hidden(ui, chat, index, msg.id, false);
        }
        Action::React => {
            message_ops::open_reaction(chat, index, msg.id);
        }
        Action::ToggleReaction(id, kind) => {
            message_ops::toggle_reaction(ui, chat, index, msg.id, &id, kind);
        }
        Action::Renew => {
            if chat.bridge.is_some() && !msg.remote_id.is_empty() {
                let remote_id = msg.remote_id.clone();
                if chat
                    .dispatch(index, |room_id| crate::ica::IcaCommand::RenewMessage {
                        room_id,
                        message_id: remote_id,
                    })
                    .is_ok()
                {
                    ui.toast("已请求重新获取消息");
                }
            }
        }
        Action::ViewSource => {
            message_ops::open_source(chat, index, msg.id);
        }
        Action::Poke(uid) => {
            message_ops::send_poke(ui, chat, index, uid, &msg.author);
        }
        Action::SenderHistory(uid, name) => {
            lookup::open_sender(ui, chat, index, uid, &name);
        }
        Action::MarkUnread => {
            let unread_count = chat.rooms[index].messages.len().saturating_sub(row).max(1);
            let remote_room = chat.rooms[index].remote_id;
            let account_uid = chat.account_uid(chat.rooms[index].account);
            if chat.bridge.is_some() && !msg.remote_id.is_empty() {
                let _ = chat.send_command(
                    account_uid,
                    crate::ica::IcaCommand::SocketApiCall {
                        event: "markMessageUnread".into(),
                        args: vec![
                            serde_json::json!(remote_room),
                            serde_json::json!(msg.remote_id),
                        ],
                        expect_ack: true,
                    },
                );
            }
            chat.rooms[index].manual_unread = true;
            chat.rooms[index].unread = unread_count;
            ui.toast(format!("已从此条标为未读（{unread_count} 条）"));
        }
        Action::PlayVoice(url) => {
            voice::toggle_message_voice(ui, chat, index, msg.id, &url);
        }
        Action::DownloadFile(slot) => {
            if let Some(dl) = msg.downloads.get(slot) {
                transfers::start_download(ui, chat, index, dl, None, false);
            }
        }
        Action::SaveFileAs(slot) => {
            if let Some(dl) = msg.downloads.get(slot).cloned() {
                let acc = chat.rooms[index].account;
                let rid = chat.rooms[index].id;
                chat.transfers.pending_save_as = Some((acc, rid, dl));
                ui.show_file_dialog(
                    ("transfer-save-as", rid),
                    FileDialog::open_folder().title("选择保存附件的文件夹"),
                );
            }
        }
        Action::OpenVideo(slot) => {
            if let Some(dl) = msg.downloads.get(slot).cloned() {
                transfers::open_video(chat, index, msg.id, dl);
            }
        }
        Action::SetEssence(enable) => {
            if directory::set_essence(chat, index, &msg.remote_id, enable) {
                ui.toast(if enable {
                    "已请求设为群精华"
                } else {
                    "已请求移出群精华"
                });
            } else {
                ui.toast("设置群精华失败").warning();
            }
        }
    }
}
