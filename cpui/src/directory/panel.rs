//! 一个窗口一张资料卡，命令发送前再次校验来源窗口与会话。
use crate::windows;
use cpui::{FileDialog, FileDialogOutcome, Ui, Window};

use serde_json::{Value, json};

use crate::directory::manage::Action;
use crate::directory::{
    Key, avatar_url, board, contacts, essence, export, files, honor, load_members, loading, manage,
    members, roster, set_self_card,
};
use crate::ica::IcaCommand;
use crate::model::Chat;

const DIALOG: &str = "ica-directory";

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum GroupTab {
    #[default]
    Members,
    Notices,
    Files,
    Essence,
    Honor,
}

#[derive(Default)]
pub struct Panel {
    pub account: usize,
    key: Option<Key>,
    selected: Option<i64>,
    opening: bool,
    groups: bool,
    tab: GroupTab,
    query: String,
    page: usize,
    remark_input: String,
    nick_input: String,
    error: Option<String>,
    confirm: Option<Action>,
}

pub fn open(chat: &mut Chat) {
    let accounts = chat.accounts();
    let account = chat
        .rooms
        .get(chat.selected)
        .map(|r| r.account)
        .filter(|a| accounts.contains(a))
        .or_else(|| accounts.first().copied())
        .unwrap_or_default();
    let mut panel = Panel {
        account,
        opening: true,
        ..Default::default()
    };
    panel.fetch(chat, false);
    chat.directory.panels.insert(Window::MAIN, panel);
}

fn request_user_profile(chat: &mut Chat, account: usize, remote_id: i64) {
    if chat.bridge.is_some()
        && remote_id > 0
        && let Some(uid) = chat.account_uid(account)
    {
        let _ = chat.send_command(
            Some(uid),
            IcaCommand::SocketApiCall {
                event: "getUserProfile".into(),
                args: vec![json!(remote_id)],
                expect_ack: true,
            },
        );
    }
}

pub fn details(ui: &Ui<'_>, chat: &mut Chat, index: usize) {
    open_tab(ui, chat, index, GroupTab::Members);
}

pub fn open_tab(ui: &Ui<'_>, chat: &mut Chat, index: usize, tab: GroupTab) {
    if windows::index(chat, ui.window()) != Some(index) {
        return;
    }
    let room = &chat.rooms[index];
    let account = room.account;
    let remote_id = room.remote_id;
    let is_group = room.group;
    let mut panel = Panel {
        account,
        key: Some(Key::of(room)),
        opening: true,
        ..Default::default()
    };
    if is_group {
        panel.switch_tab(chat, index, tab);
    } else {
        panel.fetch(chat, false);
        request_user_profile(chat, account, remote_id);
    }
    chat.directory.panels.insert(ui.window(), panel);
}

pub fn profile(ui: &Ui<'_>, chat: &mut Chat, index: usize, user_id: i64) {
    details(ui, chat, index);
    if let Some(p) = chat.directory.panels.get_mut(&ui.window())
        && user_id > 1
    {
        p.selected = Some(user_id);
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let window = ui.window();
    let Some(mut panel) = chat.directory.panels.remove(&window) else {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    };
    if let Some(key) = panel.key
        && (key.index(chat).is_none() || key.index(chat) != windows::index(chat, window))
    {
        ui.close_dialog(DIALOG);
        return;
    }
    if std::mem::take(&mut panel.opening) {
        ui.open_dialog(DIALOG);
    }

    handle_file_dialogs(ui, chat);

    let mut keep = false;
    let title = if panel.key.is_some() {
        "会话资料"
    } else {
        "通讯录"
    };
    ui.dialog(DIALOG).title(title).children(|ui| {
        let height = (ui.window_size().1 - 144.).clamp(280., 580.);
        ui.column().w_fill().h(height).gap(6).children(|ui| {
            let close = ui.row().w_fill().gap(6).items_center().children(|ui| {
                if let Some(key) = panel.key {
                    if let Some(index) = key.index(chat) {
                        ui.text(&chat.rooms[index].name).font_semibold().truncate();
                    }
                } else {
                    panel.accounts(ui, chat);
                }
                ui.spacer();
                ui.button("关闭").small().ghost().clicked()
            });
            if let Some(msg) = &panel.error {
                ui.text(msg).text_sm().muted();
            }
            if close || panel.content(ui, chat) {
                ui.close_dialog(DIALOG);
            } else {
                keep = true;
            }
        });
    });
    if keep {
        chat.directory.panels.insert(window, panel);
    }
}

fn handle_file_dialogs(ui: &mut Ui<'_>, chat: &mut Chat) {
    if let Some((account, group)) = chat.directory.extras.pending_export_contacts {
        match ui.file_dialog_outcome("dir-export-contacts") {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.directory.extras.pending_export_contacts = None;
                if let Some(path) = paths.first()
                    && let Some(book) = chat.directory.contacts.get(&account)
                {
                    let rows = &book.part(group).rows;
                    match export::export_contacts_to(path, rows, group) {
                        Ok(()) => {
                            ui.toast("已导出通讯录").success();
                        }
                        Err(e) => {
                            ui.toast(e).warning();
                        }
                    }
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.directory.extras.pending_export_contacts = None;
            }
            Some(_) | None => {}
        }
    }

    if let Some(key) = chat.directory.extras.pending_export_members {
        match ui.file_dialog_outcome(("dir-export-members", key.remote)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.directory.extras.pending_export_members = None;
                if let Some(path) = paths.first()
                    && let Some(index) = key.index(chat)
                {
                    let list = members(chat, index);
                    match export::export_members_to(path, list) {
                        Ok(()) => {
                            ui.toast("已导出群成员列表").success();
                        }
                        Err(e) => {
                            ui.toast(e).warning();
                        }
                    }
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.directory.extras.pending_export_members = None;
            }
            Some(_) | None => {}
        }
    }

    if let Some((_name, remote, is_group)) = chat.directory.extras.pending_save_avatar.clone() {
        match ui.file_dialog_outcome(("dir-save-avatar", remote)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.directory.extras.pending_save_avatar = None;
                if let Some(path) = paths.first() {
                    let url = avatar_url(remote, is_group);
                    let dest = path.clone();
                    let waker = ui.waker();
                    std::thread::spawn(move || {
                        if let Ok(parsed) = reqwest::Url::parse(&url)
                            && let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                        {
                            rt.block_on(async {
                                if let Ok(resp) = reqwest::get(parsed).await
                                    && resp.status().is_success()
                                    && let Ok(bytes) = resp.bytes().await
                                {
                                    let _ = std::fs::write(dest, &bytes);
                                }
                            });
                        }
                        waker.wake();
                    });
                    ui.toast("已开始保存头像到本地");
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.directory.extras.pending_save_avatar = None;
            }
            Some(_) | None => {}
        }
    }
}

pub fn pages(ui: &mut Ui<'_>, page: &mut usize, len: usize, size: usize) -> std::ops::Range<usize> {
    let count = len.div_ceil(size).max(1);
    *page = (*page).min(count - 1);
    if count > 1 {
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            if ui.button("上一页").small().disabled(*page == 0).clicked() {
                *page = page.saturating_sub(1);
            }
            ui.spacer();
            ui.text(format!("{} / {count} · {len} 条", *page + 1))
                .text_sm()
                .muted();
            ui.spacer();
            if ui
                .button("下一页")
                .small()
                .disabled(*page + 1 >= count)
                .clicked()
            {
                *page += 1;
            }
        });
    }
    let start = *page * size;
    start..len.min(start + size)
}

impl Panel {
    fn switch_tab(&mut self, chat: &mut Chat, index: usize, tab: GroupTab) {
        let key = Key::of(&chat.rooms[index]);
        self.tab = tab;
        self.error = None;
        match tab {
            GroupTab::Members => self.error = load_members(chat, index, false).err(),
            GroupTab::Notices if !chat.directory.boards.contains_key(&key) => {
                self.error = board::fetch(chat, key).err().map(String::from);
            }
            GroupTab::Files if !chat.directory.extras.files.contains_key(&key) => {
                files::fetch_files(chat, key)
            }
            GroupTab::Essence if !chat.directory.extras.essence.contains_key(&key) => {
                essence::fetch_essence(chat, key, 0)
            }
            GroupTab::Honor if !chat.directory.extras.honor.contains_key(&key) => {
                honor::fetch_honor(chat, key)
            }
            _ => {}
        }
    }

    fn fetch(&mut self, chat: &mut Chat, refresh: bool) {
        self.error = contacts::fetch(chat, self.account, refresh)
            .err()
            .map(String::from);
    }

    fn accounts(&mut self, ui: &mut Ui<'_>, chat: &mut Chat) {
        let accounts = chat.accounts();
        if accounts.len() > 1 && ui.button("切换账号").small().clicked() {
            let pos = accounts
                .iter()
                .position(|a| *a == self.account)
                .map_or(0, |i| (i + 1) % accounts.len());
            self.account = accounts[pos];
            self.page = 0;
            self.query.clear();
            self.fetch(chat, false);
        }
        let label = if chat.bridge.is_none() {
            "离线演示".into()
        } else {
            chat.account_uid(self.account)
                .map_or_else(|| "账号未就绪".into(), |id| format!("账号 {id}"))
        };
        ui.text(label).text_sm().truncate();
    }

    fn content(&mut self, ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
        let Some(key) = self.key else {
            return self.contacts(ui, chat);
        };
        let Some(index) = key.index(chat) else {
            return true;
        };
        if !chat.rooms[index].group {
            return self.friend(ui, chat, key, index);
        }
        if let Some(action) = self.confirm {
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
            return false;
        }
        if let Some(id) = self.selected {
            if ui.button("返回成员列表").small().clicked() {
                self.selected = None;
            }
            let (close, action) = manage::member(ui, chat, index, id);
            self.confirm = action;
            return close;
        }
        let busy = loading(chat, index);
        ui.flow().w_fill().gap(4).items_center().children(|ui| {
            if ui
                .button(format!("成员 {}", members(chat, index).len()))
                .small()
                .when(self.tab == GroupTab::Members, |b| b.primary())
                .clicked()
            {
                self.switch_tab(chat, index, GroupTab::Members);
            }
            for (tab, title) in [
                (GroupTab::Notices, "群公告"),
                (GroupTab::Files, "群文件"),
                (GroupTab::Essence, "群精华"),
                (GroupTab::Honor, "群荣誉"),
            ] {
                if ui
                    .button(title)
                    .small()
                    .when(self.tab == tab, |b| b.primary())
                    .clicked()
                {
                    self.switch_tab(chat, index, tab);
                }
            }
            ui.spacer();
            if ui.button("刷新成员").small().disabled(busy).clicked() {
                self.error = load_members(chat, index, true).err();
            }
        });

        match self.tab {
            GroupTab::Notices => {
                board::show(ui, chat, key);
                return false;
            }
            GroupTab::Files => {
                files::show_files_tab(ui, chat, key);
                return false;
            }
            GroupTab::Essence => {
                essence::show_essence_tab(ui, chat, key);
                return false;
            }
            GroupTab::Honor => {
                honor::show_honor_tab(ui, chat, key);
                return false;
            }
            GroupTab::Members => {}
        }

        let room = &chat.rooms[index];
        let room_name = room.name.clone();
        let uid = chat.account_uid(key.account).unwrap_or_default();
        let self_rank = roster(chat, index)
            .and_then(|r| r.find(uid))
            .map_or(0, |m| m.role_rank());

        ui.flow().w_fill().gap(5).items_center().children(|ui| {
            crate::shell::room_avatar(ui, chat, &chat.rooms[index], 28.0);
            ui.text(format!("群号 {}", key.remote.unsigned_abs()))
                .selectable()
                .text_sm();
            if ui.button("复制号").small().ghost().clicked() {
                ui.copy_text(key.remote.unsigned_abs().to_string());
            }
            if ui.button("复制名").small().ghost().clicked() {
                ui.copy_text(&room_name);
            }
            if ui.button("复制头像").small().ghost().clicked() {
                ui.copy_text(avatar_url(key.remote, true));
            }
            if ui.button("存头像").small().ghost().clicked() {
                chat.directory.extras.pending_save_avatar =
                    Some((room_name.clone(), key.remote, true));
                ui.show_file_dialog(
                    ("dir-save-avatar", key.remote),
                    FileDialog::save_file()
                        .title("保存群头像")
                        .file_name(format!("group-{}.png", key.remote.unsigned_abs())),
                );
            }
            ui.spacer();
            if chat.bridge.is_some() && ui.button("群签到").small().clicked() {
                self.confirm = Some(Action::Sign);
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
                    let _ = chat.send_command(
                        Some(uid),
                        IcaCommand::SocketApiCall {
                            event: "setGroupNick".into(),
                            args: vec![json!(key.remote.unsigned_abs()), json!(nick)],
                            expect_ack: true,
                        },
                    );
                }
                set_self_card(chat, index, nick);
                self.nick_input.clear();
                ui.toast("已提交群名片修改");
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
                    let _ = chat.send_command(
                        Some(uid),
                        IcaCommand::SocketApiCall {
                            event: "setGroupRemark".into(),
                            args: vec![json!(key.remote.unsigned_abs()), json!(remark)],
                            expect_ack: false,
                        },
                    );
                }
                chat.rooms[index].name = remark;
                self.remark_input.clear();
                ui.toast("已更新群备注");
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
                            .map_or("".to_owned(), |role| format!("[{role}] ")),
                        short(m.name()),
                        m.id
                    );
                    ui.row().fill().items_center().gap(4).children(|ui| {
                        crate::shell::contact_avatar(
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
        false
    }

    fn search(&mut self, ui: &mut Ui<'_>, hint: &str) -> String {
        if ui
            .text_input(&mut self.query)
            .aria_label(hint)
            .placeholder(hint)
            .clearable()
            .w_fill()
            .changed()
        {
            self.page = 0;
        }
        self.query.trim().to_lowercase()
    }

    fn contacts(&mut self, ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
        let counts = chat
            .directory
            .contacts
            .get(&self.account)
            .map(|b| [b.friends.rows.len(), b.groups.rows.len()])
            .unwrap_or_default();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            for (group, label, count) in [(false, "好友", counts[0]), (true, "群聊", counts[1])]
            {
                if ui
                    .button(format!("{label} {count}"))
                    .small()
                    .when(group == self.groups, |b| b.primary())
                    .clicked()
                {
                    self.groups = group;
                    self.page = 0;
                }
            }
            ui.spacer();
            if ui.button("导出列表").small().outline().clicked() {
                chat.directory.extras.pending_export_contacts = Some((self.account, self.groups));
                let default_name = if self.groups {
                    "groups.csv"
                } else {
                    "friends.csv"
                };
                ui.show_file_dialog(
                    "dir-export-contacts",
                    FileDialog::save_file()
                        .title("导出联系人列表（支持 .csv / .json）")
                        .file_name(default_name),
                );
            }
            if ui.button("刷新").small().clicked() {
                self.fetch(chat, true);
            }
        });
        let query = self.search(ui, "名称、备注或号码");
        let Some(book) = chat.directory.contacts.get(&self.account) else {
            return false;
        };
        let part = book.part(self.groups);
        if part.waiting {
            ui.text("正在加载通讯录…").muted();
        }
        if part.failed {
            ui.text("加载失败，请刷新；已有列表仅供参考").muted();
        }
        let rows: Vec<_> = part.rows.iter().filter(|c| c.matches(&query)).collect();
        let range = pages(ui, &mut self.page, rows.len(), 50);
        if rows.is_empty() && !part.waiting {
            ui.text("没有匹配的联系人").muted();
        }
        let mut choice = None;
        ui.key(
            ("contacts", self.account, self.groups, self.page, &query),
            |ui| {
                ui.list(range.len()).fill().row_height(42.).show(|ui, i| {
                    let c = rows[range.start + i];
                    ui.row().fill().gap(4).items_center().children(|ui| {
                        crate::shell::contact_avatar(
                            ui,
                            chat,
                            self.account,
                            c.remote,
                            self.groups,
                            &c.name,
                            30.,
                        );
                        let label = format!("{} · {}", short(&c.name), c.remote.unsigned_abs());
                        if ui
                            .button(label)
                            .w_fill()
                            .ghost()
                            .tooltip(&c.original)
                            .clicked()
                        {
                            choice = Some((c, false));
                        }
                        if ui
                            .button("资料")
                            .aria_label(format!("{}的资料", c.name))
                            .small()
                            .clicked()
                        {
                            choice = Some((c, true));
                        }
                    });
                })
            },
        );
        if let Some((c, show_details)) = choice {
            let remote = c.remote;
            let name = c.name.clone();
            match chat.open_room(self.account, remote, name) {
                Ok(index) => {
                    if show_details {
                        self.key = Some(Key::of(&chat.rooms[index]));
                        self.query.clear();
                        self.page = 0;
                        self.error = None;
                        if self.groups {
                            self.error = load_members(chat, index, false).err();
                        } else {
                            request_user_profile(chat, self.account, remote);
                        }
                    } else {
                        return true;
                    }
                }
                Err(error) => self.error = Some(error.into()),
            }
        }
        false
    }

    fn friend(&mut self, ui: &mut Ui<'_>, chat: &mut Chat, key: Key, index: usize) -> bool {
        let mut jump_group: Option<(i64, String)> = None;
        let friend_name = chat.rooms[index].name.clone();
        let mut save_remark = false;

        ui.scroll().fill().gap(8).children(|ui| {
            ui.row().gap(10).items_center().children(|ui| {
                crate::shell::room_avatar(ui, chat, &chat.rooms[index], 48.0);
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(&friend_name).font_semibold().selectable();
                    ui.text(format!("QQ 号 {}", key.remote))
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
                if let Some(c) = f.rows.iter().find(|c| c.remote == key.remote) {
                    ui.text(format!("昵称：{}", c.original)).selectable();
                    if !c.remark.is_empty() {
                        ui.text(format!("备注：{}", c.remark)).selectable();
                    }
                } else if !f.waiting && !f.failed {
                    ui.text("该账号不在好友列表").muted();
                }
            }

            if let Some(prof) = chat
                .directory
                .extras
                .profiles
                .get(&(key.account, key.remote))
            {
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

            ui.flow().gap(6).children(|ui| {
                if ui.button("复制名称").small().clicked() {
                    ui.copy_text(&friend_name);
                }
                if ui.button("复制号码").small().clicked() {
                    ui.copy_text(key.remote.to_string());
                }
                if ui.button("复制头像地址").small().clicked() {
                    ui.copy_text(avatar_url(key.remote, false));
                }
                if ui.button("保存头像").small().clicked() {
                    chat.directory.extras.pending_save_avatar =
                        Some((friend_name.clone(), key.remote, false));
                    ui.show_file_dialog(
                        ("dir-save-avatar", key.remote),
                        FileDialog::save_file()
                            .title("保存好友头像")
                            .file_name(format!("avatar-{}.png", key.remote)),
                    );
                }
                if ui.button("刷新资料").small().clicked() {
                    self.fetch(chat, true);
                    request_user_profile(chat, key.account, key.remote);
                }
            });

            // 修改好友备注 (B15)
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                let inp = ui
                    .text_input(&mut self.remark_input)
                    .placeholder("修改好友备注")
                    .aria_label("好友备注")
                    .w_fill()
                    .response();
                if (inp.submitted() || ui.button("保存备注").outline().small().clicked())
                    && !self.remark_input.trim().is_empty()
                {
                    save_remark = true;
                }
            });

            // 共同群聊 (B16)
            ui.text("共同群聊").font_semibold().text_sm();
            let common: Vec<(i64, String)> = chat
                .rooms
                .iter()
                .filter(|r| {
                    r.account == key.account
                        && r.group
                        && (r.messages.iter().any(|m| m.sender_id == key.remote)
                            || chat
                                .directory
                                .groups
                                .get(&Key::of(r))
                                .is_some_and(|roster| roster.find(key.remote).is_some()))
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
        });

        if save_remark {
            let remark = self.remark_input.trim().to_owned();
            if chat.bridge.is_some()
                && let Some(uid) = chat.account_uid(key.account)
            {
                let _ = chat.send_command(
                    Some(uid),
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

        if let Some((rid, name)) = jump_group
            && chat.open_room(key.account, rid, name).is_ok()
        {
            return true;
        }
        false
    }
}

fn short(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(10).collect()
}
