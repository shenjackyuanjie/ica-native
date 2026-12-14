//! 会话导航与账户内批量操作。保留稳定键，不保留可漂移的列表下标。

use crate::model::{Chat, Room};
use crate::shell::{Action, actions};
use cpui::{IconName, Key, Shortcut, Ui};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    account: usize,
    local: i64,
    remote: i64,
}
impl Target {
    fn of(room: &Room) -> Self {
        Self {
            account: room.account,
            local: room.id,
            remote: room.remote_id,
        }
    }
    fn index(self, chat: &Chat) -> Option<usize> {
        if self.account != chat.room().account {
            return None;
        }
        chat.rooms
            .iter()
            .position(|r| !r.hidden && Self::of(r) == self)
    }
}

#[derive(Default)]
pub struct Navigation {
    back: Vec<Target>,
    forward: Vec<Target>,
    shortcuts: Vec<Target>,
    batch: Option<Batch>,
}

impl Navigation {
    pub fn visit(&mut self, from: &Room, to: &Room) {
        if from.id == to.id || from.account != to.account {
            return;
        }
        if self.back.len() >= 64 {
            self.back.remove(0);
        }
        self.back.push(Target::of(from));
        self.forward.clear();
    }
    pub fn quick(&self, room: &Room) -> bool {
        self.shortcuts.contains(&Target::of(room))
    }
    pub fn toggle(&mut self, ui: &mut Ui<'_>, room: &Room) {
        let key = Target::of(room);
        if self.quick(room) {
            self.shortcuts.retain(|x| *x != key);
            return;
        }
        let count = self
            .shortcuts
            .iter()
            .filter(|s| s.account == room.account)
            .count();
        if count >= 9 {
            ui.toast("每个账号最多设置 9 个快捷会话").warning();
            return;
        }
        self.shortcuts.push(key);
        ui.toast(format_args!("本次运行按 Alt+{} 打开此会话", count + 1));
    }
}

fn travel(ui: &mut Ui<'_>, chat: &mut Chat, back: bool) {
    let nav = &chat.shell.navigation;
    let history = if back { &nav.back } else { &nav.forward };
    let Some((pos, index)) = history.iter().enumerate().rev().find_map(|(pos, key)| {
        key.index(chat)
            .filter(|i| *i != chat.selected)
            .map(|i| (pos, i))
    }) else {
        ui.toast("没有可切换的访问记录");
        return;
    };
    let old = Target::of(chat.room());
    let nav = &mut chat.shell.navigation;
    if back {
        nav.back.remove(pos);
        nav.forward.push(old);
    } else {
        nav.forward.remove(pos);
        nav.back.push(old);
    }
    chat.shell.reveal = true;
    chat.shell.list_open = false;
    chat.select(index);
    if crate::windows::detached(ui, chat) {
        crate::windows::open(ui, chat);
    }
}

fn quick_targets(chat: &Chat) -> impl Iterator<Item = Target> + '_ {
    let account = chat.room().account;
    chat.shell
        .navigation
        .shortcuts
        .iter()
        .copied()
        .filter(move |x| x.account == account)
}

pub fn shortcuts(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    let back = ui.shortcut_pressed(Shortcut::new(Key::Left).alt());
    let forward = ui.shortcut_pressed(Shortcut::new(Key::Right).alt());
    if back || forward {
        ui.take_key(if back { Key::Left } else { Key::Right });
        travel(ui, chat, back);
        return true;
    }
    let Some(n) = ('1'..='9').position(|key| ui.shortcut_pressed(Shortcut::new(key).alt())) else {
        return false;
    };
    let target = quick_targets(chat).nth(n).and_then(|key| key.index(chat));
    if let Some(i) = target {
        chat.shell.reveal = true;
        actions::apply(ui, chat, i, Action::Open);
    }
    true
}

#[derive(Clone, Copy)]
enum Operation {
    Read,
    Hide,
    Restore,
}
struct Batch {
    operation: Operation,
    rooms: Vec<(Target, i64, usize)>,
}

fn eligible(room: &Room, operation: Operation) -> bool {
    match operation {
        Operation::Read => room.unread > 0,
        Operation::Hide => {
            !room.pinned
                && !room.hidden
                && room.unread == 0
                && room.draft.is_empty()
                && room.reply.is_none()
        }
        Operation::Restore => room.hidden,
    }
}

pub fn button(ui: &mut Ui<'_>, chat: &mut Chat) {
    let account = chat.room().account;
    let trigger = ui
        .button("会话管理")
        .icon(IconName::More)
        .ghost()
        .icon_only()
        .tooltip("会话管理与快捷导航")
        .response();
    let mut batch = None;
    let mut target = None;
    ui.dropdown_menu(&trigger).children(|ui| {
        ui.menu_label("当前账号");
        if ui
            .menu_item(crate::i18n::text(ui).account_resources)
            .icon(IconName::Inbox)
            .clicked()
        {
            crate::resources::open(chat);
        }
        if ui.menu_item("全群自动签到").icon(IconName::Timer).clicked() {
            crate::auto_sign::open(chat);
        }
        for (action, label, icon) in [
            (Operation::Read, "全部已读", IconName::Check),
            (Operation::Hide, "隐藏未置顶的已读会话", IconName::EyeOff),
            (Operation::Restore, "恢复所有隐藏会话", IconName::Eye),
        ] {
            let matches = |r: &Room| r.account == account && eligible(r, action);
            if ui
                .menu_item(label)
                .icon(icon)
                .disabled(!chat.rooms.iter().any(matches))
                .clicked()
            {
                let rooms = chat
                    .rooms
                    .iter()
                    .filter(|r| matches(r))
                    .map(|room| (Target::of(room), room.activity_ms, room.unread))
                    .collect();
                batch = Some(Batch {
                    operation: action,
                    rooms,
                });
            }
        }
        ui.menu_separator();
        if ui
            .menu_item("后退")
            .icon(IconName::ArrowLeft)
            .shortcut(Shortcut::new(Key::Left).alt())
            .disabled(
                !chat
                    .shell
                    .navigation
                    .back
                    .iter()
                    .any(|key| key.index(chat).is_some_and(|i| i != chat.selected)),
            )
            .clicked()
        {
            travel(ui, chat, true);
        }
        if ui
            .menu_item("前进")
            .icon(IconName::ArrowRight)
            .shortcut(Shortcut::new(Key::Right).alt())
            .disabled(
                !chat
                    .shell
                    .navigation
                    .forward
                    .iter()
                    .any(|key| key.index(chat).is_some_and(|i| i != chat.selected)),
            )
            .clicked()
        {
            travel(ui, chat, false);
        }
        if quick_targets(chat).next().is_some() {
            ui.menu_label("快捷会话 · 本次运行");
            for (digit, key) in ('1'..='9').zip(quick_targets(chat)) {
                if let Some(i) = key.index(chat)
                    && ui
                        .menu_item(&chat.rooms[i].name)
                        .shortcut(Shortcut::new(digit).alt())
                        .clicked()
                {
                    target = Some(i);
                }
            }
        }
    });
    if let Some(index) = target {
        actions::apply(ui, chat, index, Action::Open);
    }
    if let Some(batch) = batch {
        chat.shell.navigation.batch = Some(batch);
        ui.open_dialog("chat-batch");
    }
}

pub fn confirm(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(batch) = chat.shell.navigation.batch.as_ref() else {
        return;
    };
    let (title, explain) = match batch.operation {
        Operation::Read => (
            "全部已读",
            "当前账号所有未读会话（含隐藏会话）将标为已读。连接时同步到 Bridge。",
        ),
        Operation::Hide => (
            "批量隐藏",
            "仅本次运行隐藏当前账号未置顶、已读且无草稿的会话，可随时恢复。",
        ),
        Operation::Restore => ("恢复隐藏会话", "恢复当前账号下所有隐藏会话。"),
    };
    let confirmed = ui
        .alert_dialog(
            "chat-batch",
            format_args!("{title} · {} 个会话", batch.rooms.len()),
        )
        .description(explain)
        .cancel("取消")
        .confirm("确认")
        .confirmed();
    if !confirmed {
        if !ui.is_dialog_open("chat-batch") {
            chat.shell.navigation.batch = None;
        }
        return;
    }
    let batch = chat.shell.navigation.batch.take().unwrap();
    let mut skipped = batch.rooms.len();
    let account = chat.room().account;
    // 确认期间如果有新消息或切换身份，不对变化后的会话执行原请求。
    let targets: std::collections::HashMap<_, _> = batch
        .rooms
        .into_iter()
        .map(|(key, stamp, count)| (key.local, (key, stamp, count)))
        .collect();
    for i in 0..chat.rooms.len() {
        let room = &chat.rooms[i];
        if room.account != account
            || !eligible(room, batch.operation)
            || targets.get(&room.id) != Some(&(Target::of(room), room.activity_ms, room.unread))
        {
            continue;
        }
        match batch.operation {
            Operation::Read => {
                if actions::mark_read(chat, i).is_err() {
                    continue;
                }
            }
            Operation::Hide => chat.rooms[i].hidden = true,
            Operation::Restore => chat.rooms[i].hidden = false,
        }
        skipped -= 1;
    }
    if skipped > 0 {
        ui.toast(format_args!("{skipped} 个会话已变化或不可用，请重新检查"))
            .warning();
    }
    ui.request_repaint();
}
