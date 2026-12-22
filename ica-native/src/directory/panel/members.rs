//! 成员列表、群管理操作和好友资料卡。

use cpui::{FileDialog, Ui};
use serde_json::{Value, json};

use crate::directory::manage::Action;
use crate::directory::panel::{Panel, pages, request_user_profile, short};
use crate::directory::{Key, avatar_url, demo, manage, roster, set_self_card};
use crate::ica::IcaCommand;
use crate::model::Chat;

impl Panel {
    pub fn confirm_action(
        &mut self,
        ui: &mut Ui<'_>,
        chat: &mut Chat,
        key: Key,
        index: usize,
        action: Action,
    ) {
        ui.text(format!(
            "群号 {} · 账号 {}",
            key.remote.unsigned_abs(),
            chat.account_uid(key.account).unwrap_or_default()
        ))
        .text_sm();
        ui.text(action.question()).font_semibold();
        if let Some(m) = action.target().and_then(|id| roster(chat, index)?.find(id)) {
            ui.text(format!("{} · {}", m.name(), m.id)).selectable();
        }
        ui.row().gap(6).children(|ui| {
            if ui.button("取消").clicked() {
                self.confirm = None;
            }
            if ui.button("确认操作").primary().clicked() {
                self.confirm = None;
                self.error = action.run(chat, key).err().map(String::from);
            }
        });
    }

    pub fn selected_member(
        &mut self,
        ui: &mut Ui<'_>,
        chat: &mut Chat,
        index: usize,
        id: i64,
    ) -> bool {
        if ui.button("返回成员列表").small().clicked() {
            self.selected = None;
        }
        let (close, action) = manage::member(ui, chat, index, id);
        self.confirm = action;
        close
    }

    pub fn members(&mut self, ui: &mut Ui<'_>, chat: &mut Chat, key: Key, index: usize) {
        let room = &chat.rooms[index];
        let room_name = room.name.clone();
        let uid = chat.account_uid(key.account).unwrap_or_default();
        let self_rank = roster(chat, index)
            .and_then(|r| r.find(uid))
            .map_or(0, |m| m.role_rank());
        self.group_header(ui, chat, key, index, room_name);
        self.group_actions(ui, chat, key, index, self_rank);
        if chat.is_demo() {
            ui.text("演示名片、群备注仅在本次运行内修改；签到、禁言、退群等需要在线连接")
                .text_sm()
                .muted();
        }
        self.member_list(ui, chat, key, index);
    }

    fn group_header(
        &mut self,
        ui: &mut Ui<'_>,
        chat: &mut Chat,
        key: Key,
        index: usize,
        room_name: String,
    ) {
        let offline = chat.is_demo();
        ui.flow().w_fill().gap(5).items_center().children(|ui| {
            crate::chat::shell::room_avatar(ui, chat, &chat.rooms[index], 28.0);
            ui.text(format!("群号 {}", key.remote.unsigned_abs()))
                .selectable()
                .text_sm();
            if ui.button("复制号").small().ghost().clicked() {
                ui.copy_text(key.remote.unsigned_abs().to_string());
            }
            if ui.button("复制名").small().ghost().clicked() {
                ui.copy_text(&room_name);
            }
            if !offline && ui.button("复制头像").small().ghost().clicked() {
                ui.copy_text(avatar_url(key.remote, true));
            }
            if ui.button("存头像").small().ghost().clicked() {
                chat.directory.extras.pending_save_avatar =
                    Some((room_name.clone(), key.remote, true));
                let dialog = FileDialog::save_file()
                    .title("保存群头像")
                    .file_name(format!("group-{}.png", key.remote.unsigned_abs()));
                ui.show_file_dialog(
                    ("dir-save-avatar", key.remote),
                    if offline {
                        dialog.filter("PNG 图片", &["png"])
                    } else {
                        dialog
                    },
                );
            }
            ui.spacer();
            if chat.bridge.is_some() && ui.button("群签到").small().clicked() {
                self.confirm = Some(Action::Sign);
            }
            let web = ui
                .button(if offline {
                    "网页管理（需在线）"
                } else {
                    "网页管理"
                })
                .small()
                .ghost()
                .disabled(offline)
                .clicked();
            if !offline && web {
                let opened = reqwest::Url::parse(&format!(
                    "https://qun.qq.com/manage.html#/gid/{}",
                    key.remote.unsigned_abs()
                ))
                .map_err(|_| "群管理地址无效")
                .and_then(|url| {
                    crate::chat::history::launch_browser(&url).map_err(|_| "无法启动浏览器")
                });
                match opened {
                    Ok(()) => {
                        ui.toast("已在浏览器打开群管理页面，登录后可继续操作")
                            .success();
                    }
                    Err(error) => {
                        ui.toast(error).warning();
                    }
                }
            }
            if ui.button("导出成员").small().outline().clicked() {
                chat.directory.extras.pending_export_members = Some(key);
                ui.show_file_dialog(
                    ("dir-export-members", key.remote),
                    FileDialog::save_file()
                        .title("导出群成员（支持 .csv / .json）")
                        .file_name(format!("members-{}.csv", key.remote.unsigned_abs())),
                );
            }
        });
    }

    fn group_actions(
        &mut self,
        ui: &mut Ui<'_>,
        chat: &mut Chat,
        key: Key,
        index: usize,
        self_rank: u8,
    ) {
        // 群名片(E03) / 群备注(B15) / 全员禁言(E05) / 退群解散(E07)
        ui.flow().w_fill().gap(4).items_center().children(|ui| {
            ui.text_input(&mut self.nick_input)
                .placeholder("本人新群名片")
                .aria_label("本人新群名片")
                .w(130);
            if ui
                .button("改名片")
                .small()
                .outline()
                .disabled(self.nick_input.trim().is_empty())
                .clicked()
            {
                let nick = self.nick_input.trim().to_owned();
                if chat.bridge.is_some() {
                    let _ = chat.submit_to_room(
                        index,
                        IcaCommand::SocketApiCall {
                            event: "setGroupNick".into(),
                            args: vec![json!(key.remote.unsigned_abs()), json!(nick)],
                            expect_ack: true,
                        },
                    );
                }
                set_self_card(chat, index, nick);
                self.nick_input.clear();
                ui.toast(if chat.is_demo() {
                    "已更新本次演示的群名片"
                } else {
                    "已提交群名片修改"
                });
            }
            ui.text_input(&mut self.remark_input)
                .placeholder("新群备注")
                .aria_label("新群备注")
                .w(110);
            if ui
                .button("改备注")
                .small()
                .outline()
                .disabled(self.remark_input.trim().is_empty())
                .clicked()
            {
                let remark = self.remark_input.trim().to_owned();
                if chat.bridge.is_some() {
                    let _ = chat.submit_to_room(
                        index,
                        IcaCommand::SocketApiCall {
                            event: "setGroupRemark".into(),
                            args: vec![json!(key.remote.unsigned_abs()), json!(remark)],
                            expect_ack: false,
                        },
                    );
                }
                chat.rooms[index].name = remark;
                self.remark_input.clear();
                ui.toast(if chat.is_demo() {
                    "已更新本次演示的群备注"
                } else {
                    "已更新群备注"
                });
            }
            if chat.bridge.is_some() && self_rank > 0 {
                if ui.button("全员禁言").small().outline().clicked() {
                    self.confirm = Some(Action::WholeBan(true));
                }
                if ui.button("解除全禁").small().ghost().clicked() {
                    self.confirm = Some(Action::WholeBan(false));
                }
            }
            if chat.bridge.is_some() {
                let is_owner = self_rank >= 2;
                if ui
                    .button(if is_owner { "解散群" } else { "退群" })
                    .small()
                    .danger()
                    .clicked()
                {
                    self.confirm = Some(Action::Leave(is_owner));
                }
            }
        });
    }

    fn member_list(&mut self, ui: &mut Ui<'_>, chat: &mut Chat, key: Key, index: usize) {
        if let Some(r) = roster(chat, index) {
            if let Some(msg) = r.error.or(r.note) {
                ui.text(msg).text_sm().muted();
            }
            if r.loading {
                ui.text("正在加载成员…").text_sm().muted();
            }
            let query = self.search(ui, "昵称、群名片、备注、头衔或 QQ 号");
            let found: Vec<_> = r
                .rows
                .iter()
                .filter(|m| {
                    m.matches_search(&query)
                        || m.role_label().is_some_and(|role| role.contains(&query))
                })
                .collect();
            let range = pages(ui, &mut self.page, found.len(), 50);
            if found.is_empty() && !r.loading {
                ui.text("没有匹配的群成员").muted();
            }
            ui.key(("members", key, self.page, &query), |ui| {
                ui.list(range.len()).fill().row_height(38.).show(|ui, i| {
                    let m = found[range.start + i];
                    let title = format!(
                        "{}{} · {}",
                        m.role_label()
                            .map_or(String::new(), |role| format!("[{role}] ")),
                        short(m.name()),
                        m.id
                    );
                    ui.row().fill().items_center().gap(4).children(|ui| {
                        crate::chat::shell::contact_avatar(
                            ui,
                            chat,
                            key.account,
                            m.id,
                            false,
                            m.name(),
                            28.,
                        );
                        if ui.button(title).ghost().w_fill().clicked() {
                            self.selected = Some(m.id);
                        }
                    });
                })
            });
        }
    }

    pub fn friend(&mut self, ui: &mut Ui<'_>, chat: &mut Chat, key: Key, index: usize) -> bool {
        let mut jump_group: Option<(i64, String)> = None;
        let friend_name = chat.rooms[index].name.clone();
        let mut save_remark = false;

        ui.scroll().fill().gap(8).children(|ui| {
            friend_header(ui, chat, key, index, &friend_name);
            if let Some(prof) = chat
                .directory
                .extras
                .profiles
                .get(&(key.account, key.remote))
            {
                friend_metadata(ui, prof, &friend_name);
                friend_details(ui, prof);
            }
            self.friend_actions(ui, chat, key, &friend_name);
            if chat.is_demo() {
                ui.text("离线通讯录仅供浏览；修改好友备注需要在线连接")
                    .text_sm()
                    .muted();
            } else {
                save_remark = self.friend_remark(ui);
            }
            ui.text("文件").font_semibold().text_sm();
            crate::directory::panel::files::show_private_files(ui, chat, index);
            jump_group = common_groups(ui, chat, key);
        });

        if save_remark {
            self.save_friend_remark(ui, chat, key, index);
        }

        if let Some((rid, name)) = jump_group
            && chat.open_room(key.account, rid, name).is_ok()
        {
            return true;
        }
        false
    }

    fn friend_actions(&mut self, ui: &mut Ui<'_>, chat: &mut Chat, key: Key, friend_name: &str) {
        let offline = chat.is_demo();
        let id = if offline {
            demo::member_id(key.remote)
        } else {
            key.remote
        };
        ui.flow().gap(6).children(|ui| {
            if ui.button("复制名称").small().clicked() {
                ui.copy_text(friend_name);
            }
            if ui.button("复制号码").small().clicked() {
                ui.copy_text(id.to_string());
            }
            if !offline && ui.button("复制头像地址").small().clicked() {
                ui.copy_text(avatar_url(key.remote, false));
            }
            if ui.button("保存头像").small().clicked() {
                chat.directory.extras.pending_save_avatar =
                    Some((friend_name.to_owned(), key.remote, false));
                let dialog = FileDialog::save_file()
                    .title("保存好友头像")
                    .file_name(format!("avatar-{id}.png"));
                ui.show_file_dialog(
                    ("dir-save-avatar", key.remote),
                    if offline {
                        dialog.filter("PNG 图片", &["png"])
                    } else {
                        dialog
                    },
                );
            }
            if ui.button("刷新资料").small().clicked() {
                self.fetch(chat, true);
                request_user_profile(chat, key.account, key.remote);
            }
        });
    }

    fn friend_remark(&mut self, ui: &mut Ui<'_>) -> bool {
        // 修改好友备注 (B15)
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            let inp = ui
                .text_input(&mut self.remark_input)
                .placeholder("修改好友备注")
                .aria_label("好友备注")
                .w_fill()
                .response();
            (inp.submitted() || ui.button("保存备注").outline().small().clicked())
                && !self.remark_input.trim().is_empty()
        })
    }

    fn save_friend_remark(&mut self, ui: &mut Ui<'_>, chat: &mut Chat, key: Key, index: usize) {
        let remark = self.remark_input.trim().to_owned();
        if chat.bridge.is_some() {
            let _ = chat.submit_to_room(
                index,
                IcaCommand::SocketApiCall {
                    event: "setFriendRemark".into(),
                    args: vec![json!(key.remote), json!(remark)],
                    expect_ack: false,
                },
            );
        }
        chat.rooms[index].name = remark.clone();
        if let Some(book) = chat.directory.contacts.get_mut(&key.account)
            && let Some(entry) = book
                .friends
                .rows
                .iter_mut()
                .find(|c| c.remote == key.remote)
        {
            entry.remark = remark.clone();
            entry.name = remark;
        }
        self.remark_input.clear();
        ui.toast("已保存好友备注");
    }
}

fn friend_header(ui: &mut Ui<'_>, chat: &Chat, key: Key, index: usize, friend_name: &str) {
    let id = if chat.is_demo() {
        demo::member_id(key.remote)
    } else {
        key.remote
    };
    ui.row().gap(10).items_center().children(|ui| {
        crate::chat::shell::room_avatar(ui, chat, &chat.rooms[index], 48.0);
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(friend_name).font_semibold().selectable();
            ui.text(format!("QQ 号 {id}"))
                .text_sm()
                .muted()
                .selectable();
        });
    });

    if let Some(book) = chat.directory.contacts.get(&key.account) {
        let f = &book.friends;
        if f.waiting {
            ui.text("正在加载好友资料…").muted();
        }
        if f.failed {
            ui.text("加载失败，请刷新").muted();
        }
        if let Some(c) = f.rows.iter().find(|c| c.remote == id) {
            ui.text(format!("昵称：{}", c.original)).selectable();
            if !c.remark.is_empty() {
                ui.text(format!("备注：{}", c.remark)).selectable();
            }
        } else if !f.waiting && !f.failed {
            ui.text("该账号不在好友列表").muted();
        }
    }
}

fn friend_metadata(ui: &mut Ui<'_>, prof: &Value, friend_name: &str) {
    if let Some(nick) = prof
        .get("nickname")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != friend_name)
    {
        ui.text(format!("资料昵称：{nick}")).text_sm().selectable();
    }
    let mut meta = Vec::new();
    if let Some(sex) = prof.get("sex").and_then(Value::as_str).map(str::trim) {
        match sex {
            "male" | "男" => meta.push("男".to_owned()),
            "female" | "女" => meta.push("女".to_owned()),
            _ => {}
        }
    }
    if let Some(age) = prof.get("age").and_then(Value::as_i64).filter(|&n| n > 0) {
        meta.push(format!("{age} 岁"));
    }
    if let Some(area) = prof
        .get("area")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        meta.push(area.to_owned());
    }
    if !meta.is_empty() {
        ui.text(meta.join(" · ")).text_sm().muted().selectable();
    }
}

fn friend_details(ui: &mut Ui<'_>, prof: &Value) {
    if let Some(birthday) = prof
        .get("birthday")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ui.text(format!("生日：{birthday}")).text_sm().muted();
    }
    if let Some(sign) = prof
        .get("sign")
        .or_else(|| prof.get("signature"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ui.text(format!("签名：{sign}")).text_sm().selectable();
    }
    if let Some(level) = prof.get("level").and_then(Value::as_i64) {
        ui.text(format!("等级：{level}")).text_sm().muted();
    }
}

fn common_groups(ui: &mut Ui<'_>, chat: &Chat, key: Key) -> Option<(i64, String)> {
    let mut jump_group = None;
    let id = if chat.is_demo() {
        demo::member_id(key.remote)
    } else {
        key.remote
    };
    // 共同群聊 (B16)
    ui.text("共同群聊").font_semibold().text_sm();
    let common: Vec<(i64, String)> = chat
        .rooms
        .iter()
        .filter(|r| {
            r.account == key.account
                && r.group
                && (r.messages.iter().any(|m| m.sender_id == id)
                    || chat
                        .directory
                        .groups
                        .get(&Key::of(r))
                        .is_some_and(|roster| roster.find(id).is_some()))
        })
        .map(|r| (r.remote_id, r.name.clone()))
        .collect();
    if common.is_empty() {
        ui.text("暂未在已加载群聊中发现共同群").text_sm().muted();
    } else {
        ui.flow().gap(4).children(|ui| {
            for (rid, name) in &common {
                if ui.button(name).outline().small().clicked() {
                    jump_group = Some((*rid, name.clone()));
                }
            }
        });
    }
    jump_group
}
