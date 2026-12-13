//! 一个窗口一张资料卡，命令发送前再次校验来源窗口与会话。
use super::manage::Action;
use super::*;
use crate::windows;
use cpui::{Ui, Window};

const DIALOG: &str = "ica-directory";
#[derive(Default)]
pub struct Panel {
    pub account: usize,
    key: Option<Key>,
    selected: Option<i64>,
    opening: bool,
    groups: bool,
    notices: bool,
    query: String,
    page: usize,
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
pub fn details(ui: &Ui<'_>, chat: &mut Chat, index: usize) {
    if windows::index(chat, ui.window()) != Some(index) {
        return;
    }
    let room = &chat.rooms[index];
    let mut panel = Panel {
        account: room.account,
        key: Some(Key::of(room)),
        opening: true,
        ..Default::default()
    };
    if room.group {
        panel.error = load_members(chat, index, false).err();
    } else {
        panel.fetch(chat, false);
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
    let mut keep = false;
    let title = if panel.key.is_some() {
        "会话资料"
    } else {
        "通讯录"
    };
    ui.dialog(DIALOG).title(title).children(|ui| {
        let height = (ui.window_size().1 - 144.).clamp(260., 540.);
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
            self.friend(ui, chat, key);
            return false;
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
        ui.row().w_fill().gap(5).items_center().children(|ui| {
            if ui
                .button(format!("成员 {}", members(chat, index).len()))
                .small()
                .when(!self.notices, |b| b.primary())
                .clicked()
            {
                self.notices = false;
            }
            if ui
                .button("群公告")
                .small()
                .when(self.notices, |b| b.primary())
                .clicked()
            {
                self.notices = true;
                if !chat.directory.boards.contains_key(&key) {
                    self.error = board::fetch(chat, key).err().map(String::from);
                }
            }
            ui.spacer();
            if ui.button("刷新成员").small().disabled(busy).clicked() {
                self.error = load_members(chat, index, true).err();
            }
        });
        if self.notices {
            board::show(ui, chat, key);
            return false;
        }
        ui.row().w_fill().gap(5).items_center().children(|ui| {
            ui.text(format!("群号 {}", key.remote.unsigned_abs()))
                .selectable()
                .text_sm();
            if ui.button("复制").small().ghost().clicked() {
                ui.copy_text(key.remote.unsigned_abs().to_string());
            }
            ui.spacer();
            if chat.bridge.is_some() && ui.button("群签到").small().clicked() {
                self.confirm = Some(Action::Sign);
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
                    if ui.button(title).ghost().w_fill().clicked() {
                        self.selected = Some(m.id);
                    }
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
            match chat.open_room(self.account, c.remote, c.name.clone()) {
                Ok(index) => {
                    if show_details {
                        self.key = Some(Key::of(&chat.rooms[index]));
                        self.query.clear();
                        self.page = 0;
                        self.error = None;
                        if self.groups {
                            self.error = load_members(chat, index, false).err();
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
    fn friend(&mut self, ui: &mut Ui<'_>, chat: &mut Chat, key: Key) {
        ui.text(format!("QQ 号 {}", key.remote)).selectable();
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
        ui.row().gap(6).children(|ui| {
            if ui.button("复制号码").clicked() {
                ui.copy_text(key.remote.to_string());
            }
            if ui.button("刷新资料").clicked() {
                self.fetch(chat, true);
            }
        });
    }
}

fn short(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(10).collect()
}
