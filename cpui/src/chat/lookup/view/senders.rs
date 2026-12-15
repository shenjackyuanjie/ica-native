//! 发言人候选列表与群成员加载入口。

use crate::chat::lookup::archive;
use crate::chat::lookup::view::{Action, avatar};
use crate::directory;
use crate::model::Chat;
use cpui::{IconName, Theme, Ui};

pub fn senders(ui: &mut Ui<'_>, chat: &Chat, index: usize) -> Option<Action> {
    let room = &chat.rooms[index];
    let sender = &room.lookup.sender;
    let known = archive::known_senders(room);
    let mut people: Vec<_> = known
        .iter()
        .map(|(id, name)| (*id, name.as_str()))
        .collect();
    let members = directory::members(chat, index);
    let needle = room.lookup.sender_filter.query.trim().to_lowercase();
    let matches = |id: i64, name: &str| {
        needle.is_empty()
            || name.to_lowercase().contains(&needle)
            || (id > 0 && id.to_string().contains(&needle))
    };
    people.retain(|(id, name)| matches(*id, name));
    let recent = people.len();
    for member in members {
        if matches(member.id, member.name())
            && !people[..recent].iter().any(|(id, _)| *id == member.id)
        {
            people.push((member.id, member.name()));
        }
    }
    let label = if people.is_empty() {
        "可直接输入 QQ 号或昵称，按回车搜索"
    } else if members.is_empty() {
        "近期发言人"
    } else {
        "近期发言人及群成员"
    };
    let mut picked = None;
    ui.row()
        .w_fill()
        .px(20)
        .h(38)
        .items_center()
        .children(|ui| {
            ui.text(sender.error.as_deref().unwrap_or(label))
                .text_sm()
                .muted()
                .truncate()
                .w_fill();
            if room.group && members.is_empty() {
                if directory::loading(chat, index) {
                    ui.spinner();
                } else if ui
                    .button("加载群成员")
                    .ghost()
                    .small()
                    .icon(IconName::Users)
                    .clicked()
                {
                    picked = Some(Action::Members);
                }
            }
        });
    let t = ui.theme();
    ui.key("people", |ui| {
        ui.list(people.len()).fill().row_height(56).show(|ui, i| {
            let (id, name) = &people[i];
            ui.row()
                .fill()
                .mx(8)
                .px(12)
                .gap(12)
                .rounded(8)
                .items_center()
                .hover(|s| s.bg(t.muted))
                .children(|ui| {
                    avatar(ui, chat, room.account, *id, name);
                    ui.text(name).w_fill().truncate();
                    if *id > 0 {
                        ui.text(id).text_sm().muted();
                    }
                    ui.icon(IconName::ChevronRight).size(16);
                    ui.with_theme(
                        Theme {
                            control_height: 56.,
                            ..t
                        },
                        |ui| {
                            if ui
                                .button("")
                                .link()
                                .absolute()
                                .inset(0)
                                .aria_label(name)
                                .aria_description("查看发言")
                                .clicked()
                            {
                                picked = Some(Action::Sender(*id, (*name).to_owned()));
                            }
                        },
                    );
                });
        })
    });
    picked
}
