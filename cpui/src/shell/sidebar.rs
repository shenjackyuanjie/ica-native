//! 会话列表：分组标题、搜索、未读筛选与可见行。

use cpui::{IconName, Key, Ui};

use crate::groups::Filter;
use crate::model::Chat;
use crate::shell::{actions, manage, rail, room_row, visible_rooms};
use crate::{directory, preferences};

pub fn sidebar(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    focus_search: bool,
    mut reset: bool,
    has_rail: bool,
    socket: &mut crate::socket::SocketUi,
) {
    let tr = crate::i18n::text(ui);
    ui.row().w_fill().h(62).pl(18).pr(14).gap(7).children(|ui| {
        if !has_rail {
            reset |= rail::account_button(ui, chat, 32.);
        }
        let account = chat.room().account;
        let (title, size) = match chat.groups.selected(account) {
            Filter::All => (tr.messages, 21),
            Filter::Group => (tr.room_group, 21),
            Filter::Private => (tr.room_private, 21),
            Filter::Custom(i) => (
                chat.groups
                    .custom(account)
                    .get(i)
                    .map_or(tr.messages, |g| g.name.as_str()),
                18,
            ),
        };
        ui.heading(title)
            .text_size(size)
            .truncate()
            .font_bold()
            .w_fill();
        if ui
            .button(tr.shell_contacts)
            .icon(IconName::Users)
            .icon_only()
            .ghost()
            .tooltip(tr.shell_contacts_tooltip)
            .clicked()
        {
            directory::open(chat);
        }
        let (icon, hint) = if ui.theme().is_dark() {
            (IconName::Sun, tr.shell_theme_light)
        } else {
            (IconName::Moon, tr.shell_theme_dark)
        };
        if ui
            .button(hint)
            .ghost()
            .icon(icon)
            .icon_only()
            .tooltip(hint)
            .clicked()
        {
            preferences::toggle_theme(ui, chat);
        }
        preferences::button(ui);
    });
    let account = chat.room().account;
    if reset {
        chat.shell.show_hidden = false;
    }
    let submit = ui.row().w_fill().px(14).gap(4).pb(12).children(|ui| {
        let shell = &mut chat.shell;

        let search = ui
            .text_input(&mut shell.query)
            .icon(IconName::Search)
            .placeholder(tr.shell_search)
            .aria_label(tr.shell_search)
            .clearable()
            .h(36)
            .tooltip(tr.shell_search_tooltip)
            .response();
        if focus_search {
            ui.focus(&search);
        }
        reset |= search.changed();
        let toggle = ui.button(tr.shell_unread).tooltip(tr.shell_unread_tooltip);
        let toggle = if shell.unread_only {
            toggle.primary()
        } else {
            toggle.ghost()
        };
        if toggle.clicked() {
            shell.unread_only = !shell.unread_only;
            reset = true;
        }
        manage::button(ui, chat, socket);
        search.submitted()
    });
    let shell = &mut chat.shell;

    if chat.rooms.iter().any(|r| r.account == account && r.hidden) {
        let title = if shell.show_hidden {
            tr.shell_hidden_back
        } else {
            tr.shell_hidden_title
        };
        ui.row().w_fill().px(14).pb(5).children(|ui| {
            if ui
                .button(title)
                .icon(if shell.show_hidden {
                    IconName::ArrowLeft
                } else {
                    IconName::EyeOff
                })
                .small()
                .ghost()
                .clicked()
            {
                shell.show_hidden = !shell.show_hidden;
                shell.query.clear();
                shell.unread_only = false;
                reset = true;
            }
        });
    } else {
        shell.show_hidden = false;
    }
    let visible = visible_rooms(chat);
    let shell = &mut chat.shell;
    if visible.is_empty() {
        ui.column().fill().center().gap(10).muted().children(|ui| {
            ui.icon(IconName::Inbox).size(30);
            let has_query = !shell.query.trim().is_empty();
            if shell.unread_only && !has_query {
                ui.text(tr.shell_empty_unread);
            } else {
                ui.text(tr.shell_empty_search);
            }
            if (has_query
                || shell.unread_only
                || shell.show_hidden
                || chat.groups.selected(account) != Filter::All)
                && ui.button(tr.shell_show_all).ghost().clicked()
            {
                shell.query.clear();
                shell.unread_only = false;
                shell.show_hidden = false;
                chat.groups.select(account, Filter::All);
            }
        });
        return;
    }
    let mut pending = submit.then_some((visible[0], actions::Action::Open));
    let height = if chat.preferences.reading().density.compact() {
        54.
    } else {
        66.
    };
    let list = ui
        .list(visible.len())
        .fill()
        .row_height(height + 4.)
        .row_key(|row| chat.rooms[visible[row]].id)
        .show(|ui, row| {
            let index = visible[row];
            let room = &chat.rooms[index];
            let hit = room_row::room_row(ui, chat, index, height);
            if hit.double_clicked() {
                pending = Some((index, actions::Action::Detached));
            } else if hit.clicked() {
                pending = Some((index, actions::Action::Open));
            }
            if let Some(action) = ui
                .context_menu(&hit)
                .children(|ui| actions::menu(ui, room, true, actions::is_quick(chat, room)))
                .flatten()
            {
                pending = Some((index, action));
            }
        });
    if reset {
        ui.set_top_row(&list, 0, 0);
    }
    if std::mem::take(&mut chat.shell.reveal)
        && let Some(row) = visible.iter().position(|&i| i == chat.selected)
    {
        ui.scroll_to_row(&list, row);
    }
    if let Some((index, action)) = pending {
        ui.take_key(Key::Enter);
        actions::apply(ui, chat, index, action);
    }
}

pub fn counter(ui: &mut Ui<'_>, count: usize, muted: bool) {
    let t = ui.theme();
    let (bg, fg) = if muted {
        (t.border, t.muted_foreground)
    } else {
        (t.accent, t.accent_foreground)
    };
    ui.row()
        .h(19)
        .min_w(19)
        .px(5)
        .center()
        .rounded_full()
        .bg(bg)
        .children(|ui| {
            let label = if count > 99 {
                "99+".into()
            } else {
                count.to_string()
            };
            ui.text(label)
                .text_size(11)
                .font_semibold()
                .tabular_nums(true)
                .text_color(fg);
        });
}
