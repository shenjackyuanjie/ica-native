//! 会话导航、窗口分栏和全局外观。

mod rail;
#[cfg(test)]
#[path = "shell/tests/shell.rs"]
mod tests;

use cpui::{Appearance, BaseColor, Color, Gradient, IconName, Key, Shortcut, Theme, Ui};

use crate::groups::Filter;
use crate::model::{Chat, Room};
use crate::{lookup, preferences, windows};

const ITEM_HEIGHT: f32 = 66.0;

#[derive(Default)]
pub struct Shell {
    query: String,
    unread_only: bool,
    list_open: bool,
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
    let width = ui.window_size().0;
    let narrow = width < 720.0;
    let search = ui.shortcut_pressed(Shortcut::command('k'));
    if !narrow {
        chat.shell.list_open = false;
    } else if search || ui.back_pressed() {
        chat.shell.list_open = true;
    }
    let t = ui.theme();
    if chat.rooms.is_empty() || (chat.bridge.is_some() && chat.room().account == 0) {
        ui.column().fill().center().gap(10).muted().children(|ui| {
            ui.icon(IconName::MessageCircle).size(36);
            ui.text(&chat.status);
        });
        return;
    }
    let has_rail = !chat.groups.disable_chat_group && !chat.groups.hide_chat_group_sidebar;
    let shortcut = has_rail.then(|| rail::shortcut(ui, chat)).flatten();
    if shortcut.is_some() {
        chat.shell.list_open = narrow;
    }
    ui.row().fill().bg(t.background).children(|ui| {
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
    preferences::show(ui, chat);
}

fn sidebar(ui: &mut Ui<'_>, chat: &mut Chat, focus_search: bool, mut reset: bool, has_rail: bool) {
    ui.row().w_fill().h(62).pl(18).pr(14).gap(7).children(|ui| {
        if !has_rail {
            reset |= rail::account_button(ui, chat, 32.);
        }
        let account = chat.room().account;
        let (title, size) = match chat.groups.selected(account) {
            Filter::All => ("消息", 21),
            Filter::Group => ("群聊", 21),
            Filter::Private => ("私聊", 21),
            Filter::Custom(i) => (
                chat.groups
                    .custom(account)
                    .get(i)
                    .map_or("消息", |g| g.name.as_str()),
                18,
            ),
        };
        ui.heading(title)
            .text_size(size)
            .truncate()
            .font_bold()
            .w_fill();
        let (icon, hint) = if chat.dark {
            (IconName::Sun, "切换到浅色")
        } else {
            (IconName::Moon, "切换到深色")
        };
        if ui
            .button(hint)
            .ghost()
            .icon(icon)
            .icon_only()
            .tooltip(hint)
            .clicked()
        {
            chat.dark = !chat.dark;
            ui.set_appearance(if chat.dark {
                Appearance::Dark
            } else {
                Appearance::Light
            });
        }
        preferences::button(ui);
    });
    let account = chat.room().account;
    let shell = &mut chat.shell;
    let submit = ui.row().w_fill().px(14).gap(6).pb(12).children(|ui| {
        let search = ui
            .text_input(&mut shell.query)
            .icon(IconName::Search)
            .placeholder("搜索会话")
            .aria_label("搜索会话")
            .clearable()
            .h(36)
            .tooltip("按名称搜索会话 · Ctrl+K")
            .response();
        if focus_search {
            ui.focus(&search);
        }
        reset |= search.changed();
        let toggle = ui.button("未读").tooltip("只看未读会话");
        let toggle = if shell.unread_only {
            toggle.primary()
        } else {
            toggle.ghost()
        };
        if toggle.clicked() {
            shell.unread_only = !shell.unread_only;
            reset = true;
        }
        search.submitted()
    });
    let has_query = !shell.query.trim().is_empty();
    let visible = chat
        .groups
        .visible(account, &chat.rooms, &shell.query, shell.unread_only);
    if visible.is_empty() {
        ui.column().fill().center().gap(10).muted().children(|ui| {
            ui.icon(IconName::Inbox).size(30);
            if shell.unread_only && !has_query {
                ui.text("没有未读消息");
            } else {
                ui.text("未找到匹配的会话");
            }
            if (has_query || shell.unread_only || chat.groups.selected(account) != Filter::All)
                && ui.button("显示全部会话").ghost().clicked()
            {
                shell.query.clear();
                shell.unread_only = false;
                chat.groups.select(account, Filter::All);
            }
        });
        return;
    }
    let mut open = submit.then_some(visible[0]);
    let list = ui
        .list(visible.len())
        .fill()
        .row_height(ITEM_HEIGHT + 4.)
        .row_key(|row| chat.rooms[visible[row]].id)
        .show(|ui, row| {
            let index = visible[row];
            if room_row(
                ui,
                &chat.rooms[index],
                index == chat.selected,
                chat.preferences.hide_previews,
            ) {
                open = Some(index);
            }
        });
    if reset {
        ui.set_top_row(&list, 0, 0);
    }
    if let Some(index) = open {
        // 快捷打开会话时，不能让同一次回车落到目标会话的草稿。
        ui.take_key(Key::Enter);
        chat.shell.list_open = false;
        chat.select(index);
    }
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

fn room_row(ui: &mut Ui<'_>, room: &Room, selected: bool, hide_previews: bool) -> bool {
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
                    .top((ITEM_HEIGHT - 26.) / 2.)
                    .size(3, 26)
                    .rounded_full()
                    .bg(t.accent);
            }
            ui.row().fill().px(11).gap(11).children(|ui| {
                avatar(ui, &room.avatar, room.color, 42.0);
                ui.column().w_fill().gap(5).children(|ui| {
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
                            ui.text("草稿").text_color(t.danger).text_sm();
                        }
                        let summary = if hide_previews {
                            room_kind(room).to_owned()
                        } else if draft && room.draft.text.trim().is_empty() {
                            "[附件]".to_owned()
                        } else if draft {
                            excerpt(&room.draft.text)
                        } else {
                            preview(room)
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
                    control_height: ITEM_HEIGHT,
                    ..t
                },
                |ui| {
                    ui.button("")
                        .link()
                        .absolute()
                        .inset(0)
                        .aria_label(&room.name)
                        .aria_description(format_args!("{} 条未读", room.unread))
                        .clicked()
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

fn preview(room: &Room) -> String {
    let Some(last) = room.messages.last() else {
        return excerpt(&room.subtitle);
    };
    let mut s = if room.group && !last.system && !last.author.is_empty() {
        format!("{}：", excerpt(&last.author))
    } else {
        String::new()
    };
    if last.images.len() > 1 {
        s.push_str(&format!("[{} 张图片] ", last.images.len()));
    } else if !last.images.is_empty() {
        s.push_str("[图片] ");
    }
    if let Some(file) = &last.file {
        s.push_str(&format!("[文件] {} ", excerpt(file)));
    }
    s.push_str(&excerpt(&last.text));
    s
}

fn room_kind(room: &Room) -> &'static str {
    if room.group { "群聊" } else { "私聊" }
}

fn header(ui: &mut Ui<'_>, chat: &mut Chat, narrow: bool) {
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
                    .button("返回会话列表")
                    .icon(IconName::ArrowLeft)
                    .ghost()
                    .icon_only()
                    .tooltip("返回会话列表")
                    .clicked()
            {
                chat.shell.list_open = true;
            }
            let room = chat.room();
            avatar(ui, &room.avatar, room.color, 38.0);
            ui.column().w_fill().gap(3).children(|ui| {
                ui.text(&room.name).text_size(17).font_semibold().truncate();
                if chat.bridge.is_some() {
                    ui.text(room_kind(room)).text_sm().muted();
                } else if !room.subtitle.is_empty() {
                    ui.text(&room.subtitle).text_sm().muted().truncate();
                }
            });
            ui.row().gap(2).children(|ui| {
                if !windows::detached(ui, chat) {
                    lookup::button(ui, chat);
                    if ui
                        .button("独立窗口打开")
                        .ghost()
                        .icon(IconName::ExternalLink)
                        .icon_only()
                        .tooltip("独立窗口打开")
                        .clicked()
                    {
                        windows::open(ui, chat);
                    }
                }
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
    let title = if chat.auto_push {
        "推送中"
    } else {
        "离线演示"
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
            .menu_item("模拟一条来信")
            .icon(IconName::MessageCircle)
            .clicked()
        {
            chat.simulate();
        }
        if ui.menu_item("自动推送").checked(chat.auto_push).clicked() {
            chat.auto_push = !chat.auto_push;
            ui.request_repaint();
        }
    });
}
