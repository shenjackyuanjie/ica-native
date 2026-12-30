//! 卡片只记录操作；列表结束后再按触发窗口与消息处理，避免编辑错会话。

use std::collections::HashSet;
use std::path::PathBuf;

use crate::chat::history::{content, media};
use crate::{
    app::windows,
    chat::composer,
    chat::lookup,
    chat::message_ops,
    directory,
    media::transfers,
    media::voice,
    model::{Chat, Message, Mode, Room},
};
use cpui::{ClipboardImage, Color, FileDialog, IconName, Response, Ui};

/// 单条与批量撤回共用当前会话、账号和群角色的本地门禁。撤回时限仍由服务端判定。
pub struct RecallPermission {
    mode: Mode,
    uid: Option<i64>,
    group_admin: bool,
    owners: HashSet<i64>,
}

impl RecallPermission {
    pub fn new(chat: &Chat, room: &Room) -> Self {
        let mode = chat.mode();
        let uid = if mode == Mode::Live
            && !chat
                .bridge
                .as_ref()
                .is_some_and(|bridge| bridge.can_dispatch(room))
        {
            None
        } else {
            chat.account_uid(room.account)
        };
        let mut permission = Self {
            mode,
            uid,
            group_admin: false,
            owners: HashSet::new(),
        };
        if room.group
            && mode != Mode::ReadOnly
            && let Some(uid) = uid
        {
            let view = directory::roster_view(chat, directory::Key::of(room));
            if view.state == directory::RosterState::Loaded
                && view
                    .rows
                    .iter()
                    .any(|member| member.id == uid && member.role_rank() > 0)
            {
                permission.group_admin = true;
                permission.owners.extend(
                    view.rows
                        .iter()
                        .filter(|member| member.role_rank() == 2)
                        .map(|member| member.id),
                );
            }
        }
        permission
    }

    pub fn check(&self, message: &Message) -> Result<(), &'static str> {
        if self.mode == Mode::ReadOnly {
            return Err("只读历史库不能撤回消息");
        }
        if !message_ops::Selection::selectable(message) {
            return Err("该消息已不可撤回");
        }
        if self.mode == Mode::Live {
            if self.uid.is_none() {
                return Err("账号或会话不可用，未提交撤回请求");
            }
            if message.remote_id.is_empty() {
                return Err("该消息缺少远端 ID，无法撤回");
            }
        }
        if (message.mine && (self.mode == Mode::Demo || self.uid == Some(message.sender_id)))
            || (self.group_admin
                && message.sender_id > 1
                && !message.role.eq_ignore_ascii_case("owner")
                && !self.owners.contains(&message.sender_id))
        {
            Ok(())
        } else {
            Err("当前会话没有撤回该消息的权限")
        }
    }
}

pub enum Action {
    BotCommand(String, bool),
    Reply,
    LocateQuote,
    OpenForward,
    OpenFlash(String),
    Mention,
    MentionUser(i64, String),
    Profile(i64),
    Favorite(usize),
    SaveImage(usize),
    SaveChatOriginal(usize),
    LoadExternal(usize),
    CopyDraft,
    CopyAvatar,
    EditResend,
    PlusOne,
    Forward,
    Recall,
    DelayRecall(u64),
    Delete,
    Hide,
    HideRecalled,
    Reveal,
    React,
    ToggleReaction(String, u8),
    Renew,
    ViewSource,
    Poke(i64),
    SenderHistory(i64, String),
    IgnoreSender(i64, String),
    MarkUnread,
    PlayVoice(usize),
    DownloadFile(usize),
    SaveFileAs(usize),
    QuotedAttachment(usize, transfers::QuotedAttachment, bool),
    OpenVideo(usize),
    PlayVideoLink(reqwest::Url),
    SetEssence(bool),
    RevealRecall,
    ManageMember(crate::directory::manage::Action),
}

pub struct Actions<'a> {
    pub message: &'a Message,
    pub room_messages: &'a [Message],
    pub selection: &'a mut message_ops::Selection,
    pub original_markdown: &'a mut HashSet<u64>,
    pub group: bool,
    pub hide_images: bool,
    pub preview: bool,
    pub reply_author: Color,
    pub reply_text: Color,
    pub can_recall: bool,
    /// 已加载的群成员权限；为空时仅请求成员名单，不展示可能越权的操作。
    pub member_roles: Option<(u8, u8)>,
    /// 消息菜单展开且缺少群成员角色时置位，由历史页在布局结束后单次加载。
    pub request_members: &'a mut bool,
    /// 菜单与列表共享悬浮祖先，菜单打开时不能用滚轮触发背景翻页。
    pub menu_open: &'a mut bool,
    /// 可见视频附件的封面缓存；预览页不传入，避免示例/偏好页触发网络请求。
    pub video_thumbnails: Option<&'a mut crate::media::transfers::VideoThumbnails>,
    pub video_waker: Option<cpui::Waker>,
    pub pending: Option<Action>,
}

impl Actions<'_> {
    pub const MORE_WIDTH: f32 = 40.0;

    pub fn body_interactive(&self) -> bool {
        !self.selection.active()
    }

    pub fn member(&self) -> bool {
        !self.preview && self.message.sender_id > 1 && (self.group || !self.message.mine)
    }

    pub fn more(&mut self, ui: &mut Ui<'_>) {
        if self.preview {
            return;
        }
        // 只画图标不启用 icon_only，避免聊天界面弹出悬停提示；可访问名称仍保留。
        let more = ui
            .button("")
            .small()
            .w(Self::MORE_WIDTH)
            .ghost()
            .icon(IconName::More)
            .aria_label("消息操作")
            .disabled(!self.body_interactive())
            .response();
        if self.body_interactive() {
            ui.dropdown_menu(&more).children(|ui| self.menu(ui, None));
        }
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
        *self.menu_open = true;
        let msg = self.message;
        if self.group {
            *self.request_members = true;
        }
        if ui.menu_item("成员资料").clicked() {
            self.pending = Some(Action::Profile(msg.sender_id));
        }
        if self.group && !msg.mine && ui.menu_item("@ 发言人").clicked() {
            self.pending = Some(Action::Mention);
        }
        if !msg.mine
            && ui
                .menu_item(crate::app::i18n::text(ui).group_member_poke)
                .clicked()
        {
            self.pending = Some(Action::Poke(msg.sender_id));
        }
        if self.group
            && !msg.mine
            && let Some((actor_rank, target_rank)) = self.member_roles
            && actor_rank > target_rank
            && target_rank < 2
        {
            ui.submenu(crate::app::i18n::text(ui).group_member_mute)
                .children(|ui| {
                    for (label, seconds) in [
                        (crate::app::i18n::text(ui).group_member_mute_1m, 60),
                        (crate::app::i18n::text(ui).group_member_mute_10m, 600),
                        (crate::app::i18n::text(ui).group_member_mute_1h, 3600),
                        (crate::app::i18n::text(ui).group_member_mute_1d, 86400),
                        (
                            crate::app::i18n::text(ui).group_member_mute_max_minus_one,
                            crate::ica::GROUP_BAN_MAX_DURATION - 60,
                        ),
                        (crate::app::i18n::text(ui).group_member_unmute, 0),
                    ] {
                        if ui.menu_item(label).clicked() {
                            self.pending = Some(Action::ManageMember(
                                crate::directory::manage::Action::Ban(msg.sender_id, seconds),
                            ));
                        }
                    }
                });
            if actor_rank >= 2 {
                let (label, enable) = if target_rank == 0 {
                    (crate::app::i18n::text(ui).group_member_set_admin, true)
                } else {
                    (crate::app::i18n::text(ui).group_member_remove_admin, false)
                };
                if ui.menu_item(label).clicked() {
                    self.pending = Some(Action::ManageMember(
                        crate::directory::manage::Action::Admin(msg.sender_id, enable),
                    ));
                }
            }
        }
        if ui.menu_item("TA 的发言记录").clicked() {
            self.pending = Some(Action::SenderHistory(msg.sender_id, msg.author.clone()));
        }
        if self.group
            && !msg.mine
            && ui
                .menu_item(crate::app::i18n::text(ui).chat_ignore_sender)
                .clicked()
        {
            self.pending = Some(Action::IgnoreSender(msg.sender_id, msg.author.clone()));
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
        if ui.menu_item("复制头像").clicked() {
            self.pending = Some(Action::CopyAvatar);
        }
    }

    fn menu(&mut self, ui: &mut Ui<'_>, slot: Option<usize>) {
        *self.menu_open = true;
        let msg = self.message;
        self.picture_menu(ui, slot);
        if self.group && !msg.mine && !msg.system {
            *self.request_members = true;
        }
        if msg.can_reveal_recall() && ui.menu_item("显示").icon(IconName::Eye).clicked() {
            self.pending = Some(Action::RevealRecall);
        }
        if !msg.system && ui.menu_item("回复").icon(IconName::Undo).clicked() {
            self.pending = Some(Action::Reply);
        }
        if !msg.system && ui.menu_item("+1").clicked() {
            self.pending = Some(Action::PlusOne);
        }
        if !msg.system && ui.menu_item("转发").icon(IconName::Share).clicked() {
            self.pending = Some(Action::Forward);
        }
        if !msg.system && ui.menu_item("表情回应").icon(IconName::Smile).clicked() {
            self.pending = Some(Action::React);
        }
        if !msg.system
            && copyable(msg)
            && ui.menu_item("复制到编辑区").icon(IconName::Edit).clicked()
        {
            self.pending = Some(Action::CopyDraft);
        }
        if message_ops::editable_source(msg, false) && ui.menu_item("编辑重发").clicked() {
            self.pending = Some(Action::EditResend);
        }
        ui.menu_separator();
        if msg.markdown && !msg.system && !msg.recalled() && !msg.text.is_empty() {
            let tr = crate::app::i18n::text(ui);
            let original = self.original_markdown.contains(&msg.id);
            let label = if original {
                tr.history_render_markdown
            } else {
                tr.history_show_original
            };
            if ui.menu_item(label).clicked() {
                if original {
                    self.original_markdown.remove(&msg.id);
                } else {
                    self.original_markdown.insert(msg.id);
                }
                ui.request_repaint();
            }
        }
        if !msg.system
            && !msg.text.is_empty()
            && ui.menu_item("复制文本").icon(IconName::Copy).clicked()
        {
            ui.copy_text(content::readable(&msg.text));
            ui.toast("已复制文本");
        }
        if !msg.system
            && let Some(quote) = &msg.quote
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
        if !msg.system
            && let Some(file) = &msg.file
            && ui.menu_item("复制文件名").icon(IconName::File).clicked()
        {
            ui.copy_text(file);
            ui.toast("已复制文件名");
        }
        if !msg.system && !msg.downloads.is_empty() {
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
        }
        self.quoted_menu(ui);
        ui.menu_separator();
        if ui
            .menu_item("从此条标为未读")
            .icon(IconName::Mail)
            .clicked()
        {
            self.pending = Some(Action::MarkUnread);
        }
        if !msg.system
            && !msg.remote_id.is_empty()
            && ui.menu_item("重新获取").icon(IconName::Refresh).clicked()
        {
            self.pending = Some(Action::Renew);
        }
        if !msg.system
            && self.group
            && !msg.remote_id.is_empty()
            && ui.menu_item("设为群精华").icon(IconName::Award).clicked()
        {
            self.pending = Some(Action::SetEssence(true));
        }
        if !msg.system
            && (msg.code.is_some() || msg.raw_msg.is_some() || !msg.text.is_empty())
            && ui.menu_item("查看源码").icon(IconName::Code).clicked()
        {
            self.pending = Some(Action::ViewSource);
        }
        if ui.menu_item("隐藏消息").icon(IconName::EyeOff).clicked() {
            self.pending = Some(
                if msg.visibility.deleted && msg.visibility.reveal && !msg.hidden {
                    Action::HideRecalled
                } else {
                    Action::Hide
                },
            );
        }
        if self.can_recall
            && ui
                .menu_item("撤回消息")
                .icon(IconName::Undo)
                .danger()
                .clicked()
        {
            self.pending = Some(Action::Recall);
        }
        if self.can_recall && msg.mine {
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
                if ui
                    .menu_item(format!(
                        "{}…",
                        crate::app::i18n::text(ui).group_member_custom_mute
                    ))
                    .clicked()
                {
                    self.pending = Some(Action::Profile(msg.sender_id));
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
        if !msg.system {
            self.selection.menu(ui, msg);
        }
    }

    fn picture_menu(&mut self, ui: &mut Ui<'_>, hit: Option<usize>) {
        let msg = self.message;
        if self.hide_images
            || msg.system
            || msg.hidden
            || msg.visibility.redaction().is_some()
            || msg.images.is_empty()
        {
            return;
        }
        let count = msg.images.len();
        let direct = hit
            .filter(|&slot| slot < count)
            .or((count == 1).then_some(0));
        if let Some(slot) = direct {
            if count > 1 {
                ui.menu_label(format!("图片 {} / {count}", slot + 1));
            }
            self.picture_items(ui, slot);
        }
        for slot in (0..count).filter(|slot| Some(*slot) != direct) {
            ui.submenu(format!("图片 {}", slot + 1))
                .icon(IconName::Image)
                .children(|ui| self.picture_items(ui, slot));
        }
        ui.menu_separator();
    }

    fn quoted_menu(&mut self, ui: &mut Ui<'_>) {
        let msg = self.message;
        let original = msg.quote_id.as_deref().and_then(|id| {
            self.room_messages
                .iter()
                .find(|message| message.remote_id == id)
        });
        let files = transfers::quoted_attachments(msg, original);
        if files.is_empty() {
            return;
        }
        ui.menu_separator();
        let many = files.len() > 1;
        for (slot, file) in files.into_iter().enumerate() {
            if many {
                let name = file
                    .file
                    .name
                    .as_deref()
                    .filter(|name| transfers::storage::safe_name(name))
                    .unwrap_or("附件");
                ui.submenu(format!("引用 {}：{name}", slot + 1))
                    .icon(IconName::File)
                    .children(|ui| {
                        self.quoted_items(ui, slot, file);
                    });
            } else {
                self.quoted_items(ui, slot, file);
            }
        }
    }

    fn quoted_items(&mut self, ui: &mut Ui<'_>, slot: usize, file: transfers::QuotedAttachment) {
        let download = ui
            .menu_item("下载引用附件")
            .icon(IconName::Download)
            .clicked();
        let save_as = ui
            .menu_item("引用附件另存为")
            .icon(IconName::Save)
            .clicked();
        if download || save_as {
            self.pending = Some(Action::QuotedAttachment(slot, file, save_as));
        }
    }

    fn picture_items(&mut self, ui: &mut Ui<'_>, slot: usize) {
        let picture = &self.message.images[slot];
        let bytes = picture.display_bytes();
        let preview = picture.bytes.is_none() && picture.preview.is_some();
        if ui
            .menu_item(if preview {
                "复制图片预览"
            } else {
                "复制图片"
            })
            .icon(IconName::Copy)
            .disabled(bytes.is_none())
            .clicked()
            && let Some(bytes) = bytes
        {
            media::copy(ui, bytes);
        }
        if picture.bytes.is_some() {
            if ui.menu_item("保存图片").icon(IconName::Save).clicked() {
                self.pending = Some(Action::SaveImage(slot));
            }
            if ui.menu_item("收藏表情").clicked() {
                self.pending = Some(Action::Favorite(slot));
            }
        } else if ui
            .menu_item(crate::app::i18n::text(ui).chat_original_save_as)
            .icon(IconName::Save)
            .disabled(!crate::media::original_save::eligible(picture))
            .clicked()
        {
            self.pending = Some(Action::SaveChatOriginal(slot));
        }
        if let Some(url) = crate::media::viewer::source_url(picture).or(picture.external.as_deref())
            && ui.menu_item("复制图片地址").icon(IconName::Link).clicked()
        {
            ui.copy_text(url);
            ui.toast("已复制图片地址");
        }
        if picture.remote.is_none()
            && picture.external.is_some()
            && ui
                .menu_item("手动显示外链图片")
                .icon(IconName::ExternalLink)
                .clicked()
        {
            self.pending = Some(Action::LoadExternal(slot));
        }
    }
}

pub fn handle(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, row: usize, action: Action) {
    let msg = chat.rooms[index].messages[row].clone();
    match action {
        Action::BotCommand(command, reply) => {
            if chat.is_read_only() {
                return;
            }
            let room = &mut chat.rooms[index];
            if !room.draft.is_empty() || room.reply.is_some() {
                ui.toast("编辑区已有草稿，请先发送或清空后再插入指令")
                    .warning();
                return;
            }
            // 不执行消息里的 enter 参数，发送前由用户检查草稿。
            if let Err(error) = room.draft.copy_from(command, &[], None, false) {
                ui.toast(error).warning();
                return;
            }
            if reply {
                room.reply = Some(msg.as_reference());
            }
            *windows::focus(chat, ui.window()) = true;
        }
        Action::Reply => {
            if chat.rooms[index].draft.edit_in_flight() {
                return;
            }
            chat.rooms[index].reply = Some(msg.as_reference());
            *windows::focus(chat, ui.window()) = true;
        }
        Action::OpenForward => {
            crate::chat::forward::open(ui, chat, index, msg.id);
        }
        Action::OpenFlash(share) => {
            let account = chat.rooms[index].account;
            crate::features::resources::open_flash_share(ui, chat, account, share);
        }
        Action::LocateQuote => {
            if let Some(remote) = msg.quote_id.as_deref().filter(|s| !s.is_empty()) {
                if let Some(original) = chat.rooms[index]
                    .messages
                    .iter()
                    .find(|item| item.remote_id == remote && !item.system && !item.hidden)
                {
                    chat.history
                        .jump_to_message(chat.rooms[index].id, original.id);
                } else {
                    crate::chat::lookup::jump_remote(chat, index, remote.to_owned());
                }
                ui.request_repaint();
            } else {
                ui.toast("原消息未加载或已不可见");
            }
        }
        Action::Mention => {
            composer::mention(chat, ui, msg.sender_id, &msg.author);
        }
        Action::MentionUser(user, name) => {
            composer::mention(chat, ui, user, &name);
        }
        Action::Profile(user) => directory::profile(ui, chat, index, user),
        Action::CopyAvatar => {
            let (room, sender) = (&chat.rooms[index], msg.sender_id);
            if let Some(bitmap) =
                crate::media::avatars::lookup(chat.bridge.as_ref(), room.account, sender, false)
            {
                if let Some(image) = ClipboardImage::from_bitmap(&bitmap) {
                    ui.copy_image(image);
                    ui.toast("已复制头像");
                } else {
                    ui.toast("头像格式不支持复制").warning();
                }
            } else {
                ui.toast("头像尚未加载，请稍后重试").warning();
            }
        }
        Action::ManageMember(action) => {
            let key = directory::Key::of(&chat.rooms[index]);
            match action.run(chat, key) {
                Ok(()) => ui.toast("已提交群管理操作"),
                Err(error) => ui.toast(error).warning(),
            };
        }
        Action::RevealRecall => {
            message_ops::reveal_recalled(ui, chat, index, row);
        }
        Action::LoadExternal(slot) => {
            let available = chat.rooms[index]
                .messages
                .get(row)
                .and_then(|message| message.images.get(slot))
                .is_some_and(|picture| picture.remote.is_none() && picture.external.is_some());
            if available {
                let room = chat.rooms[index].id;
                chat.history.confirm_external(room, msg.id, slot);
                ui.open_dialog(super::EXTERNAL_DIALOG);
            }
        }
        Action::Favorite(slot) => {
            if let Some(bytes) = msg.images.get(slot).and_then(|pic| pic.bytes.clone()) {
                let account = chat.rooms[index].account;
                let result = chat.favorites.add(account, bytes);
                ui.toast(result.err().unwrap_or("已收藏表情"));
            }
        }
        Action::SaveChatOriginal(slot) => {
            let message = chat.rooms[index].messages[row].id;
            crate::media::original_save::choose(ui, chat, index, message, slot);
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
                let stem =
                    crate::preferences::image_filename_stem(chat, &format!("ica-{}", msg.id));
                chat.rooms[index].selection.save_image = Some((msg.id, slot));
                ui.show_file_dialog(
                    ("msg-ops-save-single", rid),
                    FileDialog::save_file()
                        .title("保存图片")
                        .file_name(format!("{stem}.{ext}")),
                );
            }
        }
        Action::CopyDraft => {
            // 先解析文件、引用与偏好，再借出会话，避免同时可变借用 chat 的两个字段。
            let account = chat.rooms[index].account;
            let saved = downloaded(chat, account, &msg);
            let auto_detect = !chat.preferences.committed_reading().disable_type_detection;
            let super_face_enabled = !chat.preferences.reading().disable_super_face;
            let quote = msg
                .quote_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .and_then(|id| {
                    chat.rooms[index]
                        .messages
                        .iter()
                        .find(|m| !m.system && !m.hidden && m.remote_id == id)
                        .map(Message::as_reference)
                });
            let room = &mut chat.rooms[index];
            // 复制是整份草稿的替换：编辑区里有正文、附件、引用或正在编辑重发时都不静默覆盖，
            // 否则正文会变成编辑重发的提交内容，或者用户正在写的草稿被清掉。
            if !room.draft.is_empty() || room.reply.is_some() {
                ui.toast("编辑区已有草稿，请先发送或清空后再复制").warning();
                return;
            }
            // 卡片与转发消息只带正文和引用，不把卡片里的媒体硬塞进编辑区。
            let (pictures, file) = if msg.forward.is_none() {
                (&msg.images[..], saved)
            } else {
                (&[][..], None)
            };
            // 附件都带不进来、消息又没有正文时，保持原草稿不变，只说明原因。
            if msg.text.is_empty()
                && !pictures.iter().any(|pic| pic.bytes.is_some())
                && file.is_none()
            {
                ui.toast(if msg.images.is_empty() {
                    "文件还没有下载，请先下载"
                } else {
                    "图片还没有加载，无法复制到编辑区"
                })
                .warning();
                return;
            }
            // 只有来源消息确实是超级表情（面板插入后发出的，或对方发来且未被关闭渲染的整串标记）
            // 才在复制成功后保留超级表情身份；手打的同形文字复制回去仍是普通文本。
            let source_text = content::readable(&msg.text);
            let source_face = msg.super_face
                || (!msg.mine
                    && super_face_enabled
                    && crate::chat::superface::parse(&source_text).is_some());
            let count = match room.draft.copy_from(
                source_text.into_owned(),
                pictures,
                file.as_deref(),
                auto_detect,
            ) {
                Ok(count) => count,
                Err(error) => {
                    ui.toast(error).warning();
                    return;
                }
            };
            if source_face {
                room.draft.mark_super_face();
            }
            room.reply = quote;
            *windows::focus(chat, ui.window()) = true;
            let mut notes = Vec::new();
            let failed = count < pictures.len();
            if count > 0 {
                notes.push(format!("{count} 张图片"));
            }
            if failed {
                notes.push(format!("{} 张未加载", pictures.len() - count));
            }
            if let Some(path) = &file {
                let name = path
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                notes.push(name);
            }
            let text = if notes.is_empty() {
                "已复制到编辑区".to_owned()
            } else {
                format!("已复制到编辑区：{}", notes.join("，"))
            };
            if failed {
                ui.toast(text).warning();
            } else {
                ui.toast(text);
            }
        }
        Action::EditResend => match message_ops::begin_edit(chat, index, msg.id) {
            Ok(()) => *windows::focus(chat, ui.window()) = true,
            Err(reason) => {
                ui.toast(reason).warning();
            }
        },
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
        Action::HideRecalled => {
            message_ops::hide_revealed_recall(ui, chat, index, row);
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
                let Some(message) = msg.wire.as_deref().cloned() else {
                    ui.toast("该消息缺少完整的协议数据，无法重新获取").warning();
                    return;
                };
                let remote_id = msg.remote_id.clone();
                if chat
                    .dispatch(index, |room_id| crate::ica::IcaCommand::RenewMessage {
                        room_id,
                        message_id: remote_id,
                        message,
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
        Action::IgnoreSender(uid, name) => {
            if let Err(error) = crate::chat::shell::ignore_sender(ui, chat, index, uid, &name) {
                ui.toast(error).warning();
            }
        }
        Action::MarkUnread => {
            message_ops::mark_unread(ui, chat, index, msg.id);
        }
        Action::PlayVoice(slot) => {
            if let Some(file) = msg.downloads.get(slot) {
                voice::toggle_message_voice(ui, chat, index, msg.id, slot, &file.url);
            }
        }
        Action::DownloadFile(slot) => {
            if let Some(dl) = msg.downloads.get(slot) {
                transfers::start_chat_download(ui, chat, index, dl, None);
            }
        }
        Action::SaveFileAs(slot) => {
            if let Some(dl) = msg.downloads.get(slot).cloned() {
                transfers::choose_save_folder(ui, chat, index, dl, "选择保存附件的文件夹");
            }
        }
        Action::QuotedAttachment(slot, expected, save_as) => {
            transfers::request_quoted_attachment(ui, chat, index, msg.id, slot, expected, save_as);
        }
        Action::OpenVideo(slot) => {
            if let Some(dl) = msg.downloads.get(slot).cloned() {
                transfers::play_video(ui, chat, index, msg.id, dl);
            }
        }
        Action::PlayVideoLink(url) => transfers::play_video_link(ui, &url),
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

pub fn load_external(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64, slot: usize) {
    if chat.bridge.is_none() {
        ui.toast("当前未连接，无法加载外链图片").warning();
        return;
    }
    let raw = chat.rooms[index]
        .messages
        .iter()
        .find(|message| message.id == message_id && !message.system && !message.hidden)
        .and_then(|message| message.images.get(slot))
        .filter(|picture| picture.remote.is_none())
        .and_then(|picture| picture.external.clone());
    let Some(remote) = raw
        .as_deref()
        .and_then(crate::media::Remote::parse_external)
    else {
        ui.toast("外链图片地址无效").warning();
        return;
    };
    let Some(picture) = chat.rooms[index]
        .messages
        .iter_mut()
        .find(|message| message.id == message_id && !message.system && !message.hidden)
        .and_then(|message| message.images.get_mut(slot))
    else {
        return;
    };
    picture.remote = Some(remote);
    picture.error = None;
    picture.image_limit = None;
    picture.loading = false;
    chat.load_picture(index, message_id, slot);
}

/// 正文、图片或附件至少有一项，才值得复制到编辑区。
fn copyable(msg: &Message) -> bool {
    !msg.text.is_empty()
        || !msg.images.is_empty()
        || !msg.downloads.is_empty()
        || msg.file.is_some()
}

/// 附件本地副本的判定：必须是同一账号、同一个下载地址，且文件仍在磁盘上。
/// URL 缺失或只是同名同大小时一律不认，宁可让用户先下载，也不塞进别人的文件。
pub fn same_download(
    account: usize,
    job_account: usize,
    job_url: Option<&str>,
    file_url: &str,
) -> bool {
    account == job_account && !file_url.is_empty() && job_url.is_some_and(|url| url == file_url)
}

fn downloaded(chat: &Chat, account: usize, msg: &Message) -> Option<PathBuf> {
    chat.transfers.jobs.iter().find_map(|job| {
        if job.status != transfers::JobStatus::Done {
            return None;
        }
        let name = job.saved_name.as_deref()?;
        let url = job.url.as_deref();
        let same = msg
            .downloads
            .iter()
            .any(|file| same_download(account, job.account, url, &file.url));
        same.then(|| job.folder.join(name))
            .filter(|path| path.is_file())
    })
}
