//! 会话导航、窗口分栏和全局外观。

mod actions;
mod manage;
mod rail;
use actions::Action;
pub use actions::{event, mark_read, options};
#[cfg(test)]
#[path = "shell/tests/shell.rs"]
mod tests;

use cpui::{BaseColor, Color, Gradient, IconName, Key, Shortcut, Theme, Ui};

use crate::groups::Filter;
use crate::model::{Chat, Room};
use crate::{directory, lookup, preferences, windows};

#[derive(Default)]
pub struct Shell {
    navigation: manage::Navigation,
    query: String,
    unread_only: bool,
    show_hidden: bool,
    reveal: bool,
    pub list_open: bool,
    removing: Option<(usize, i64, i64)>,
}

pub fn theme(dark: bool) -> Theme {
    let base = if dark { Theme::dark() } else { Theme::light() };
    let tone = |light, night| Color::hex(if dark { night } else { light });
    Theme {
        background: tone(0xf5f7fb, 0x151922),
        surface: tone(0xffffff, 0x202632),
        foreground: tone(0x1b2538, 0xe8edf6),
        muted: tone(0xeff2f8, 0x2c3445),
        muted_foreground: tone(0x657188, 0xa5b2c8),
        border: tone(0xe2e7f0, 0x323b4c),
        ..base
            .with_base_color(BaseColor::Slate)
            .with_radius(9)
            .with_accent(tone(0x4760d9, 0x97acff))
    }
}

pub fn avatar_image(
    ui: &mut Ui<'_>,
    label: &str,
    color: u32,
    size: f32,
    bitmap: Option<cpui::Bitmap>,
) {
    if let Some(image) = bitmap {
        ui.avatar(label).image(&image).size(size);
    } else {
        avatar(ui, label, color, size);
    }
}

pub fn avatar(ui: &mut Ui<'_>, label: &str, color: u32, size: f32) {
    let t = ui.theme();
    let ink = Color::hex(color);
    let start = t.surface.mix(ink, if t.is_dark() { 0.45 } else { 0.24 });
    let end = t.surface.mix(ink, if t.is_dark() { 0.24 } else { 0.11 });
    ui.row()
        .size(size, size)
        .center()
        .rounded(size * 0.35)
        .bg_gradient(Gradient::linear(135.0, start, end))
        .children(|ui| {
            ui.text(label.chars().next().unwrap_or('·'))
                .text_size(size * 0.44)
                .font_semibold()
                .text_color(t.foreground.mix(ink, 0.46));
        });
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::i18n::text(ui);
    let width = ui.window_size().0;
    let narrow = width < 720.0;
    let search = ui.shortcut_pressed(Shortcut::command('k'));
    if !narrow || chat.focus_composer {
        chat.shell.list_open = false;
    } else if search || ui.back_pressed() {
        chat.shell.list_open = true;
    }
    let t = ui.theme();
    if chat.rooms.is_empty() || (chat.bridge.is_some() && chat.room().account == 0) {
        ui.column().fill().center().gap(10).muted().children(|ui| {
            ui.icon(IconName::MessageCircle).size(36);
            ui.text(&chat.status);
            if !chat.accounts().is_empty()
                && ui.button(tr.shell_contacts).icon(IconName::Users).clicked()
            {
                directory::open(chat);
            }
        });
        return;
    }
    navigate(ui, chat);
    let has_rail = !chat.groups.disable_chat_group && !chat.groups.hide_chat_group_sidebar;
    let shortcut = has_rail.then(|| rail::shortcut(ui, chat)).flatten();
    if shortcut.is_some() {
        chat.shell.list_open = narrow;
    }
    let reduce_motion = ui.theme().motion == 0.0;
    let shake = chat.desktop.shake_offset(ui, reduce_motion);
    ui.row()
        .fill()
        .pl(shake.max(0.0))
        .pr((-shake).max(0.0))
        .bg(t.background)
        .children(|ui| {
            if !narrow || chat.shell.list_open {
                let mut reset = false;
                let mut remaining = width;
                if has_rail {
                    reset = rail::show(ui, chat, shortcut);
                    remaining -= rail::WIDTH;
                }
                let side = if narrow {
                    remaining
                } else {
                    (remaining * 0.29).clamp(264.0, 332.0)
                };
                ui.column().w(side).h_fill().bg(t.surface).children(|ui| {
                    sidebar(ui, chat, search, reset, has_rail);
                });
                if narrow {
                    return;
                }
                ui.column().w(1).h_fill().bg(t.border);
            }
            ui.key("conversation", |ui| {
                ui.column().fill().children(|ui| {
                    header(ui, chat, narrow);
                    windows::body(ui, chat);
                });
            });
        });
    actions::confirm_remove(ui, chat);
    manage::confirm(ui, chat);
    preferences::show(ui, chat);
}

fn sidebar(ui: &mut Ui<'_>, chat: &mut Chat, focus_search: bool, mut reset: bool, has_rail: bool) {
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
        manage::button(ui, chat);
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
    let mut pending = submit.then_some((visible[0], Action::Open));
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
            let hit = room_row(ui, chat, index, height);
            if hit.double_clicked() {
                pending = Some((index, Action::Detached));
            } else if hit.clicked() {
                pending = Some((index, Action::Open));
            }
            if let Some(action) = ui
                .context_menu(&hit)
                .children(|ui| actions::menu(ui, room, true, chat.shell.navigation.quick(room)))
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

fn visible_rooms(chat: &Chat) -> Vec<usize> {
    let shell = &chat.shell;
    let account = chat.room().account;
    if shell.show_hidden {
        let query = shell.query.trim().to_uppercase();
        return chat
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.account == account
                    && r.hidden
                    && (!shell.unread_only || r.unread > 0)
                    && (query.is_empty()
                        || r.name.to_uppercase().contains(&query)
                        || r.remote_id.to_string().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
    }
    let mut visible = chat
        .groups
        .visible(account, &chat.rooms, &shell.query, shell.unread_only);
    visible.retain(|&i| !chat.rooms[i].hidden);
    visible
}

/// 会话导航不跳出当前账号、分组或搜索结果。避免在输入法上屏帧切房。
fn navigate(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::i18n::text(ui);
    if !ui.window_focused()
        || !ui.input().preedit.is_empty()
        || !ui.input().text.is_empty()
        || chat.shell.removing.is_some()
    {
        return;
    }
    if manage::shortcuts(ui, chat) {
        return;
    }
    if ui.shortcut_pressed(Shortcut::command('c').shift()) {
        directory::open(chat);
        return;
    }
    let previous = ui.shortcut_pressed(Shortcut::new(Key::Tab).ctrl().shift())
        || ui.shortcut_pressed(Shortcut::new(Key::Up).alt());
    let next = ui.shortcut_pressed(Shortcut::new(Key::Tab).ctrl())
        || ui.shortcut_pressed(Shortcut::new(Key::Down).alt());
    let unread = ui.shortcut_pressed(Shortcut::command('j'));
    if !(previous || next || unread) {
        return;
    }
    let visible = visible_rooms(chat);
    if visible.is_empty() {
        return;
    }
    let target = if unread {
        let Some(index) = (1..=5).rev().find_map(|priority| {
            visible
                .iter()
                .copied()
                .find(|&i| chat.rooms[i].priority == priority && chat.rooms[i].unread > 0)
        }) else {
            ui.toast(tr.shell_no_unread);
            return;
        };
        index
    } else {
        let row = visible
            .iter()
            .position(|&i| i == chat.selected)
            .map_or(0, |i| {
                if previous {
                    (i + visible.len() - 1) % visible.len()
                } else {
                    (i + 1) % visible.len()
                }
            });
        visible[row]
    };
    for key in [Key::Up, Key::Down, Key::Tab] {
        ui.take_key(key);
    }
    chat.shell.reveal = true;
    actions::apply(ui, chat, target, Action::Open);
}

pub fn room_avatar(ui: &mut Ui<'_>, chat: &Chat, room: &Room, size: f32) {
    let image = chat
        .bridge
        .as_ref()
        .and_then(|bridge| bridge.avatar(room, None));
    avatar_image(ui, &room.avatar, room.color, size, image);
}

fn counter(ui: &mut Ui<'_>, count: usize, muted: bool) {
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

fn room_row(ui: &mut Ui<'_>, chat: &Chat, index: usize, height: f32) -> cpui::Response {
    let tr = crate::i18n::text(ui);
    let room = &chat.rooms[index];
    let selected = index == chat.selected;
    let hide_previews = chat.preferences.hide_previews;
    let t = ui.theme();
    let accent = if selected { t.accent } else { t.foreground };
    let background = if selected {
        t.surface.mix(t.accent, 0.13)
    } else {
        t.surface
    };
    ui.row()
        .fill()
        .mx(9)
        .my(2)
        .rounded(10)
        .bg(background)
        .hover(|s| s.bg(background.mix(t.accent, 0.065)))
        .active(|s| s.bg(background.mix(t.accent, 0.12)))
        .children(|ui| {
            if selected {
                ui.row()
                    .absolute()
                    .left(0)
                    .top((height - 26.) / 2.)
                    .size(3, 26)
                    .rounded_full()
                    .bg(t.accent);
            }
            ui.row().fill().px(11).gap(11).children(|ui| {
                room_avatar(
                    ui,
                    chat,
                    room,
                    if chat.preferences.reading().density.compact() {
                        34.
                    } else {
                        42.
                    },
                );
                ui.column()
                    .w_fill()
                    .gap(if chat.preferences.reading().density.compact() {
                        1
                    } else {
                        5
                    })
                    .children(|ui| {
                        ui.row().w_fill().gap(5).children(|ui| {
                            ui.text(&room.name)
                                .truncate()
                                .text_size(15)
                                .font_semibold()
                                .text_color(accent);
                            if room.pinned {
                                ui.icon(IconName::Pin)
                                    .size(13)
                                    .text_color(t.muted_foreground);
                            }
                            if room.muted {
                                ui.icon(IconName::BellOff)
                                    .size(13)
                                    .text_color(t.muted_foreground);
                            }
                            ui.spacer();
                            if let Some(last) = room.messages.last() {
                                ui.text(&last.time)
                                    .muted()
                                    .text_sm()
                                    .tabular_nums(true)
                                    .layout_priority(1.0);
                            }
                        });
                        ui.row().w_fill().gap(5).h(20).children(|ui| {
                            let draft = !selected && !room.draft.is_empty();
                            if draft {
                                ui.text(tr.shell_draft).text_color(t.danger).text_sm();
                            }
                            if room.unread > 0
                                && (room.at_me || room.at_all && !chat.groups.mute_all)
                            {
                                ui.text(if room.at_me {
                                    tr.shell_at_me
                                } else {
                                    tr.shell_at_all
                                })
                                .text_sm()
                                .text_color(t.danger);
                            }
                            let summary = if hide_previews {
                                room_kind(room, tr).to_owned()
                            } else if draft && room.draft.text.trim().is_empty() {
                                tr.shell_attachment.to_owned()
                            } else if draft {
                                excerpt(&room.draft.text)
                            } else {
                                preview(room, tr)
                            };
                            ui.text(summary).truncate().muted().text_size(13).w_fill();
                            if room.unread > 0 {
                                counter(ui, room.unread, room.muted);
                            }
                        });
                    });
            });
            // 将单个键盘和指针目标置于内容之上，避免摘要文字截获点击。
            ui.with_theme(
                Theme {
                    control_height: height,
                    ..t
                },
                |ui| {
                    ui.button("")
                        .link()
                        .absolute()
                        .inset(0)
                        .aria_label(&room.name)
                        .aria_description(format_args!("{} {}", room.unread, tr.unread_suffix))
                        .response()
                },
            )
        })
}

fn excerpt(text: &str) -> String {
    text.trim_start()
        .chars()
        .take(80)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect()
}

fn preview(room: &Room, tr: &crate::i18n::Text) -> String {
    let Some(last) = room.messages.last() else {
        return excerpt(&room.subtitle);
    };
    let mut s = if room.group && !last.system && !last.author.is_empty() {
        format!("{}：", excerpt(&last.author))
    } else {
        String::new()
    };
    if last.images.len() > 1 {
        s.push_str(&format!("[{} {}] ", last.images.len(), tr.images_suffix));
    } else if !last.images.is_empty() {
        s.push_str(tr.image);
        s.push(' ');
    }
    if let Some(file) = &last.file {
        s.push_str(&format!("{} {} ", tr.file, excerpt(file)));
    }
    s.push_str(&excerpt(&last.text));
    s
}

fn room_kind(room: &Room, tr: &crate::i18n::Text) -> &'static str {
    if room.group {
        tr.room_group
    } else {
        tr.room_private
    }
}

fn header(ui: &mut Ui<'_>, chat: &mut Chat, narrow: bool) {
    let tr = crate::i18n::text(ui);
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
            room_avatar(ui, chat, room, 38.0);
            ui.column().w_fill().gap(3).children(|ui| {
                ui.text(&room.name).text_size(17).font_semibold().truncate();
                if chat.bridge.is_some() {
                    ui.text(room_kind(room, tr)).text_sm().muted();
                } else if !room.subtitle.is_empty() {
                    ui.text(&room.subtitle).text_sm().muted().truncate();
                }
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
                if chat.bridge.is_none() {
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
                ui.text(&chat.status)
                    .text_sm()
                    .truncate()
                    .tooltip(&chat.status);
            });
    }
}

fn demo_menu(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::i18n::text(ui);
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
    ui.dropdown_menu(&trigger).children(|ui| {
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
    });
}
