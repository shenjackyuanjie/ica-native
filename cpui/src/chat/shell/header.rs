//! 会话头部：房间标题、头像、检索与窗口操作，以及离线演示菜单。

use cpui::{IconName, Ui};

use crate::chat::groups;
use crate::chat::shell::actions::{self, Action, options};
use crate::chat::shell::{demo_guide, room_avatar, status_line};
use crate::model::Chat;
use crate::{app::windows, chat::lookup, directory};

pub fn header(ui: &mut Ui<'_>, chat: &mut Chat, narrow: bool) {
    directory::ensure_group_info(chat, chat.selected);
    let tr = crate::app::i18n::text(ui);
    let t = ui.theme();
    ui.row()
        .w_fill()
        .h(68)
        .px(if narrow { 10 } else { 20 })
        .gap(if narrow { 6 } else { 10 })
        .bg(t.surface)
        .children(|ui| {
            if narrow
                && ui
                    .button(tr.shell_back_to_list)
                    .icon(IconName::ArrowLeft)
                    .ghost()
                    .icon_only()
                    .tooltip(tr.shell_back_to_list)
                    .clicked()
            {
                chat.shell.list_open = true;
                chat.focus_composer = false;
            }
            let room = chat.room();
            let name = groups::room_name(room, chat.preferences.reading().clean_group_names);
            let subtitle = directory::room_subtitle(chat, room, tr);
            room_avatar(ui, chat, room, 38.0);
            ui.column().w_fill().gap(3).children(|ui| {
                ui.text(name.as_ref())
                    .text_size(17)
                    .font_semibold()
                    .truncate();
                ui.text(subtitle).text_sm().muted().truncate();
            });
            ui.row().gap(2).children(|ui| {
                if !windows::detached(ui, chat) {
                    lookup::button(ui, chat);
                    if ui
                        .button(tr.shell_open_detached)
                        .ghost()
                        .icon(IconName::ExternalLink)
                        .icon_only()
                        .tooltip(tr.shell_open_detached)
                        .clicked()
                    {
                        windows::open(ui, chat);
                    }
                }
                options(ui, chat, chat.selected);
                // 演示菜单（模拟来信等）只属于内存演示；只读历史库不能出现这些假动作。
                if chat.is_demo() {
                    demo_menu(ui, chat);
                }
            });
        });
    ui.row().w_fill().h(1).bg(t.border);
    if chat.bridge.is_some() || chat.status != "离线演示" {
        ui.row()
            .w_fill()
            .px(20)
            .py(6)
            .gap(6)
            .bg(t.muted)
            .muted()
            .children(|ui| {
                ui.icon(IconName::Info).size(14);
                status_line(ui, chat, chat.selected);
            });
    }
}

fn demo_menu(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    let title = if chat.auto_push {
        tr.shell_auto_push_running
    } else {
        tr.shell_offline_demo
    };
    let compact = ui.window_size().0 < 520.;
    let button = ui.button(title).ghost();
    let trigger = if compact {
        let icon = if chat.auto_push {
            IconName::Pause
        } else {
            IconName::PlaySquare
        };
        button.icon(icon).icon_only().tooltip(title)
    } else {
        button.icon_end(IconName::ChevronDown)
    }
    .response();
    let target = ui.dropdown_menu(&trigger).children(|ui| {
        let target = demo_guide::pick(ui, chat);
        ui.menu_separator();
        if ui
            .menu_item(tr.shell_simulate_message)
            .icon(IconName::MessageCircle)
            .clicked()
        {
            chat.simulate();
        }
        if ui
            .menu_item(tr.shell_auto_push)
            .checked(chat.auto_push)
            .clicked()
        {
            chat.auto_push = !chat.auto_push;
            ui.request_repaint();
        }
        target
    });
    if let Some(Some(index)) = target {
        actions::apply(ui, chat, index, Action::Open);
    }
}
