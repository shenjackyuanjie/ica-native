//! 会话列表：分组标题、搜索、未读筛选与可见行。

use cpui::{IconName, Key, Ui};

use crate::chat::groups::Filter;
use crate::chat::shell::{actions, assistant, manage, room_row, visible_rooms};
use crate::model::Chat;
use crate::{directory, preferences};

pub fn sidebar(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    focus_search: bool,
    mut reset: bool,
    socket: &mut crate::app::socket::SocketUi,
) {
    let tr = crate::app::i18n::text(ui);
    ui.row().w_fill().h(62).pl(18).pr(14).gap(7).children(|ui| {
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
    let normal = visible_rooms(chat);
    let assistants = super::assistant_rooms(chat);
    let assistant_empty = assistants.is_empty();
    let query_active = !chat.shell.query.trim().is_empty() || chat.shell.unread_only;
    let expanded = assistant::expanded(chat, account);
    let showing_assistant = expanded || query_active;
    let mute_all = chat.preferences.reading().mute_all;
    let mention_rooms = assistants
        .iter()
        .filter(|&&i| assistant::mentions(&chat.rooms[i], mute_all))
        .count();
    let mut toggle_assistant = None;
    if !assistants.is_empty() {
        ui.row()
            .w_fill()
            .px(14)
            .pb(6)
            .items_center()
            .gap(6)
            .children(|ui| {
                if ui
                    .button(format!("群助手 · {}", assistants.len()))
                    .small()
                    .ghost()
                    .icon(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .tooltip("群助手只收仅提及的群聊，只有 @我 或未被静音的 @全体 会提醒")
                    .clicked()
                {
                    toggle_assistant = Some(!expanded);
                }
                if mention_rooms > 0 {
                    counter(ui, mention_rooms, false);
                }
            });
    }
    let visible: Vec<usize> = if showing_assistant && !assistants.is_empty() {
        let mut rows = assistants;
        rows.extend(normal);
        rows
    } else {
        normal
    };
    if let Some(next) = toggle_assistant {
        assistant::toggle(ui, chat, account, next);
        ui.request_repaint();
    }
    let shell = &mut chat.shell;
    if visible.is_empty() {
        ui.column().fill().center().gap(10).muted().children(|ui| {
            ui.icon(IconName::Inbox).size(30);
            let has_query = !shell.query.trim().is_empty();
            if shell.unread_only && !has_query {
                ui.text(tr.shell_empty_unread);
            } else if !assistant_empty {
                ui.text("群助手已折叠，点击上方展开查看");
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
    let height = room_row::height(chat.preferences.reading().room_list_density());
    let list = ui
        .list(visible.len())
        .fill()
        .row_height(height + 4.)
        .row_key(|row| chat.rooms[visible[row]].id)
        .show(|ui, row| {
            let index = visible[row];
            let room = &chat.rooms[index];
            let hit = room_row::room_row(ui, chat, index, assistant::is_assistant(room));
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
    if let Some(next) = toggle_assistant {
        assistant::toggle(ui, chat, account, next);
        ui.request_repaint();
    }
    if let Some((index, action)) = pending {
        ui.take_key(Key::Enter);
        if actions::apply(ui, chat, index, action)
            && matches!(action, actions::Action::Open | actions::Action::Detached)
            && !chat.preferences.keep_chat_list_search_on_open
            && !chat.shell.query.trim().is_empty()
        {
            chat.shell.query.clear();
            ui.set_top_row(&list, 0, 0);
        }
    }
}

/// 未读徽标文字：100–999 显示准确数字，超过 999 收口为 999+。
pub fn badge_label(count: usize) -> String {
    if count > 999 {
        "999+".to_owned()
    } else {
        count.to_string()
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
            ui.text(badge_label(count))
                .text_size(11)
                .font_semibold()
                .tabular_nums(true)
                .text_color(fg);
        });
}
