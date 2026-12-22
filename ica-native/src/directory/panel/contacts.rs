//! 通讯录账号切换、好友与群聊列表及导出入口。

use cpui::{FileDialog, Ui};

use crate::directory::panel::{Panel, pages, request_user_profile, short};
use crate::directory::{Key, contacts, demo, load_members};
use crate::model::Chat;

impl Panel {
    pub fn fetch(&mut self, chat: &mut Chat, refresh: bool) {
        self.error = contacts::fetch(chat, self.account, refresh)
            .err()
            .map(String::from);
    }

    pub fn accounts(&mut self, ui: &mut Ui<'_>, chat: &mut Chat) {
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
        let label = if chat.is_demo() {
            "离线演示".into()
        } else if chat.is_read_only() {
            format!(
                "只读历史库 · 账号 {}",
                chat.account_uid(self.account).unwrap_or_default()
            )
        } else {
            chat.account_uid(self.account)
                .map_or_else(|| "账号未就绪".into(), |id| format!("账号 {id}"))
        };
        ui.text(label).text_sm().truncate();
    }

    pub fn contacts(&mut self, ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
        let counts = chat
            .directory
            .contacts
            .get(&self.account)
            .map_or_default(|b| [b.friends.rows.len(), b.groups.rows.len()]);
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
                        crate::chat::shell::contact_avatar(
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
            let remote = if chat.is_demo() && !self.groups {
                demo::direct_room(c.remote)
            } else {
                c.remote
            };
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
}
