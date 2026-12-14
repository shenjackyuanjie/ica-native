//! 只编辑当前账号的草稿；本地保存成功后才替换侧栏数据。

mod members;
#[cfg(test)]
#[path = "group_editor/tests/editor.rs"]
mod tests;

use cpui::{IconName, Ui};

use crate::{
    chat_groups::{ChatGroup, ChatGroups},
    groups::{Filter, Groups},
    model::{Chat, Room},
};

const DIALOG: &str = "chat-groups";

#[derive(Default)]
pub struct GroupEditor {
    opening: bool,
    draft: Option<Draft>,
}

struct Draft {
    account: usize,
    revision: u64,
    groups: ChatGroups,
    selected: Filter,
    edit: Option<Edit>,
    restoring: bool,
    error: Option<String>,
}

struct Edit {
    index: usize,
    name: String,
    search: String,
    focus: bool,
}

pub fn open(chat: &mut Chat) {
    if let Some(room) = chat.rooms.get(chat.selected) {
        begin(chat, room.account, None);
    }
}

pub fn open_at(chat: &mut Chat, account: usize, index: usize) {
    begin(chat, account, Some(index));
}

fn begin(chat: &mut Chat, account: usize, index: Option<usize>) {
    let mut draft = Draft {
        account,
        revision: chat.groups.revision(account),
        groups: ChatGroups {
            groups: chat.groups.custom(account).to_vec(),
        },
        selected: chat.groups.selected(account),
        edit: None,
        restoring: false,
        error: None,
    };
    if let Some(index) = index {
        draft.start_edit(index);
    }
    chat.group_editor = GroupEditor {
        opening: true,
        draft: Some(draft),
    };
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let editor = &mut chat.group_editor;
    let Some(draft) = &mut editor.draft else {
        return;
    };
    if chat
        .rooms
        .get(chat.selected)
        .is_none_or(|room| room.account != draft.account)
    {
        ui.close_dialog(DIALOG);
        *editor = GroupEditor::default();
        return;
    }
    if std::mem::take(&mut editor.opening) {
        ui.open_dialog(DIALOG);
    }
    let mut keep = false;
    ui.dialog(DIALOG).title("编辑聊天分组").children(|ui| {
        let height = (ui.window_size().1 - 144.).clamp(260., 520.);
        let close = ui.column().w_fill().h(height).gap(8).children(|ui| {
            // 同一连接槽位可能被另一身份重新占用，不能再显示旧草稿或接收其按钮事件。
            if chat.groups.revision(draft.account) != draft.revision {
                ui.text("分组已更新，请取消后重新打开");
                return ui.button("取消").clicked();
            }
            if draft.restoring {
                return draft.restore(ui, &mut chat.groups);
            }
            if draft.edit.is_some() {
                draft.details(ui, &chat.rooms);
            } else {
                draft.list(ui, chat.groups.has_override(draft.account));
            }
            draft.footer(ui, &mut chat.groups)
        });
        if close {
            ui.close_dialog(DIALOG);
        } else {
            keep = true;
        }
    });
    if !keep {
        editor.draft = None;
    }
}

impl Draft {
    fn start_edit(&mut self, index: usize) {
        if let Some(group) = self.groups.groups.get(index) {
            self.edit = Some(Edit {
                index,
                name: group.name.clone(),
                search: String::new(),
                focus: true,
            });
            self.error = None;
        }
    }

    fn finish_edit(&mut self) -> Result<(), String> {
        let Some(edit) = &self.edit else {
            return Ok(());
        };
        let name = edit.name.trim();
        if name.is_empty() {
            return Err("请填写分组名称".into());
        }
        if name != self.groups.groups[edit.index].name {
            if name.chars().count() > 10 || name.contains(char::is_control) {
                return Err("名称限 10 个字符，不能换行".into());
            }
            if [
                "所有聊天",
                "全部",
                "群聊",
                "私聊",
                "All Chats",
                "Group",
                "Private",
            ]
            .iter()
            .any(|s| s.eq_ignore_ascii_case(name))
            {
                return Err("不能使用内置分组名称".into());
            }
            if self.groups.groups.iter().any(|g| g.name == name) {
                return Err("分组名称已存在".into());
            }
            self.groups.rename_group(edit.index, name.into());
        }
        self.edit = None;
        self.error = None;
        Ok(())
    }

    // 编辑时保持选中的是同一个分组，而非相同位置的另一个分组。
    fn move_one(&mut self, from: usize, to: usize) {
        self.groups.move_group(from, to);
        self.selected = match self.selected {
            Filter::Custom(i) if i == from => Filter::Custom(to),
            Filter::Custom(i) if i == to => Filter::Custom(from),
            other => other,
        };
    }

    fn remove(&mut self, index: usize) {
        self.groups.remove_group(index);
        self.selected = match self.selected {
            Filter::Custom(i) if i == index => Filter::All,
            Filter::Custom(i) if i > index => Filter::Custom(i - 1),
            other => other,
        };
    }

    fn list(&mut self, ui: &mut Ui<'_>, has_override: bool) {
        enum Action {
            Edit(usize),
            Move(usize, usize),
            Remove(usize),
        }

        ui.row().w_fill().items_center().children(|ui| {
            if ui.button("新建分组").primary().clicked() {
                let index = self.groups.groups.len();
                self.groups.add_group(ChatGroup::new_empty(""));
                self.start_edit(index);
                ui.request_repaint();
            }
            ui.spacer();
            if has_override && ui.button("恢复默认分组").ghost().clicked() {
                self.restoring = true;
                self.error = None;
                ui.request_repaint();
            }
        });
        let count = self.groups.groups.len();
        if count == 0 {
            ui.column().fill().center().children(|ui| {
                ui.text("暂无自定义分组").muted();
            });
            return;
        }
        let mut action = None;
        ui.list(count).fill().row_height(44.).show(|ui, i| {
            let group = &self.groups.groups[i];
            ui.row().fill().gap(3).items_center().children(|ui| {
                if ui
                    .button(&group.name)
                    .w_fill()
                    .ghost()
                    .tooltip(format!("编辑{}", group.name))
                    .aria_label(format!("编辑{}", group.name))
                    .clicked()
                {
                    action = Some(Action::Edit(i));
                }
                for (label, icon, to) in [
                    ("上移", IconName::ArrowUp, i.checked_sub(1)),
                    (
                        "下移",
                        IconName::ArrowDown,
                        (i + 1 < count).then_some(i + 1),
                    ),
                ] {
                    if ui
                        .button(label)
                        .small()
                        .ghost()
                        .icon(icon)
                        .icon_only()
                        .disabled(to.is_none())
                        .tooltip(label)
                        .aria_label(format!("{label}{}", group.name))
                        .clicked()
                    {
                        action = to.map(|to| Action::Move(i, to));
                    }
                }
                if ui
                    .button("删除")
                    .small()
                    .ghost()
                    .aria_label(format!("删除{}", group.name))
                    .clicked()
                {
                    action = Some(Action::Remove(i));
                }
            });
        });
        if let Some(action) = action {
            match action {
                Action::Edit(i) => self.start_edit(i),
                Action::Move(from, to) => self.move_one(from, to),
                Action::Remove(i) => self.remove(i),
            }
            ui.request_repaint();
        }
    }

    fn details(&mut self, ui: &mut Ui<'_>, rooms: &[Room]) {
        let edit = self.edit.as_mut().unwrap();
        let input = ui
            .text_input(&mut edit.name)
            .w_fill()
            .placeholder("分组名称 · 最多 10 个字符")
            .aria_label("分组名称")
            .response();
        if std::mem::take(&mut edit.focus) {
            ui.focus(&input);
        }
        if input.changed() {
            self.error = None;
        }
        let group = &mut self.groups.groups[edit.index];
        ui.switch(&mut group.include_all_personal, "包含所有私聊");
        if let Some(id) = members::show(ui, rooms, self.account, group, &mut edit.search) {
            self.groups.toggle_room_in_group(edit.index, id);
            ui.request_repaint();
        }
    }

    fn save(&mut self, groups: &mut Groups) -> Result<(), String> {
        self.finish_edit()?;
        let original = groups.custom(self.account);
        let changed = self.groups.groups.len() != original.len()
            || self.groups.groups.iter().zip(original).any(|(a, b)| {
                a.name != b.name
                    || a.rooms != b.rooms
                    || a.include_all_personal != b.include_all_personal
            });
        if changed {
            groups.save(self.account, self.groups.clone(), self.selected)?;
        }
        Ok(())
    }

    fn footer(&mut self, ui: &mut Ui<'_>, groups: &mut Groups) -> bool {
        if let Some(error) = &self.error {
            let danger = ui.theme().danger;
            ui.text(error).text_color(danger).text_sm().truncate();
        } else {
            ui.text("保存全部更改，仅在本机生效").muted().text_sm();
        }
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            if self.edit.is_some() && ui.button("返回列表").ghost().clicked() {
                if let Some(edit) = &self.edit
                    && edit.name.trim().is_empty()
                    && self.groups.groups[edit.index].name.is_empty()
                {
                    self.groups.remove_group(edit.index);
                    self.edit = None;
                    self.error = None;
                } else if let Err(error) = self.finish_edit() {
                    self.error = Some(error);
                }
                ui.request_repaint();
            }
            ui.spacer();
            if ui.button("取消").clicked() {
                return true;
            }
            if ui.button("保存").primary().clicked() {
                match self.save(groups) {
                    Ok(()) => return true,
                    Err(error) => self.error = Some(error),
                }
                ui.request_repaint();
            }
            false
        })
    }

    fn restore(&mut self, ui: &mut Ui<'_>, groups: &mut Groups) -> bool {
        ui.heading("恢复默认分组？");
        ui.text("清除当前账号的本地分组和未保存的修改，恢复服务器或演示分组。不会删除聊天记录。");
        if let Some(error) = &self.error {
            let danger = ui.theme().danger;
            ui.text(error).text_color(danger).text_sm();
        }
        ui.row().w_fill().gap(6).children(|ui| {
            ui.spacer();
            if ui.button("取消").clicked() {
                self.restoring = false;
                self.error = None;
                ui.request_repaint();
            }
            if ui.button("确认恢复").primary().clicked() {
                match groups.restore(self.account) {
                    Ok(()) => return true,
                    Err(error) => self.error = Some(error),
                }
                ui.request_repaint();
            }
            false
        })
    }
}
