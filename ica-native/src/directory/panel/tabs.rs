//! 资料卡路由、群资料页签切换与按需加载。

use cpui::Ui;

use crate::directory::panel::{GroupTab, Panel};
use crate::directory::{
    Key, board, contacts, essence, files, honor, load_members, loading, members,
};
use crate::model::Chat;

impl Panel {
    pub fn switch_tab(&mut self, chat: &mut Chat, index: usize, tab: GroupTab) {
        let key = Key::of(&chat.rooms[index]);
        if self.tab != tab {
            self.notice_images = board::NoticeImages::default();
        }
        self.tab = tab;
        self.error = None;
        match tab {
            GroupTab::Members => {
                self.error = load_members(chat, index, false).err();
                if chat.is_live() {
                    // 旧备注接口没有 ACK，尽早读取原名及当前备注用于后续核对。
                    let _ = contacts::fetch(chat, key.account, false);
                }
            }
            GroupTab::Notices if !chat.directory.boards.contains_key(&key) => {
                self.error = board::fetch(chat, key).err().map(String::from);
            }
            GroupTab::Files if !chat.directory.extras.files.contains_key(&key) => {
                files::fetch_files(chat, key);
            }
            GroupTab::Essence if !chat.directory.extras.essence.contains_key(&key) => {
                essence::fetch_essence(chat, key, 0);
            }
            GroupTab::Honor if !chat.directory.extras.honor.contains_key(&key) => {
                honor::fetch_honor(chat, key);
            }
            _ => {}
        }
    }

    pub fn content(&mut self, ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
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
            self.confirm_action(ui, chat, key, index, action);
            return false;
        }
        if let Some(id) = self.selected {
            return self.selected_member(ui, chat, index, id);
        }
        self.tab_bar(ui, chat, index);
        match self.tab {
            GroupTab::Members => self.members(ui, chat, key, index),
            GroupTab::Notices => board::show(ui, chat, key, &mut self.notice_images),
            GroupTab::Files => files::show_files_tab(ui, chat, key),
            GroupTab::Essence => essence::show_essence_tab(ui, chat, key),
            GroupTab::Honor => honor::show_honor_tab(ui, chat, key),
        }
        false
    }

    fn tab_bar(&mut self, ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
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
    }
}
