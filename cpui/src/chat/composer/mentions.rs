//! 只有显式选择的成员才能生成协议提及；手打同名字符串不会补回已删除的身份。
use crate::chat::composer::{Draft, Mention};
use crate::{app::windows, directory, model::Chat};
use cpui::{Key, Response, Ui};
use std::ops::Range;

#[derive(Default)]
pub struct Tags {
    source: String,
    pub spans: Vec<(Range<usize>, Mention)>,
}

impl Tags {
    pub fn restored(text: &str, mentions: Vec<Mention>) -> Self {
        let mut tags = Self::default();
        for mention in mentions {
            if mention.user_id <= 0 || !mention.text.starts_with('@') || mention.text.len() == 1 {
                continue;
            }
            for (start, token) in text.match_indices(&mention.text) {
                let end = start + token.len();
                if tags
                    .spans
                    .iter()
                    .all(|(r, _)| r.end <= start || r.start >= end)
                {
                    tags.spans.push((start..end, mention.clone()));
                }
            }
        }
        if !tags.spans.is_empty() {
            text.clone_into(&mut tags.source);
        }
        tags
    }

    // 文本框的范围按 UTF-8 字节计。只平移编辑区外的标签；改到名字就解除绑定。
    pub fn sync(&mut self, text: &str) {
        if self.spans.is_empty() || self.source == text {
            return;
        }
        let old = &self.source;
        let prefix = old
            .bytes()
            .zip(text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old
            .bytes()
            .rev()
            .zip(text.bytes().rev())
            .take(old.len().min(text.len()) - prefix)
            .take_while(|(a, b)| a == b)
            .count();
        self.spans.retain_mut(|(r, m)| {
            if r.start >= old.len() - suffix {
                r.start = text.len() - (old.len() - r.start);
                r.end = r.start + m.text.len();
            } else if r.end > prefix {
                return false;
            }
            text.get(r.clone()) == Some(m.text.as_str())
        });
        if self.spans.is_empty() {
            self.source.clear();
        } else {
            text.clone_into(&mut self.source);
        }
    }

    pub fn outgoing(&self, text: &str) -> Vec<Mention> {
        let mut result = Vec::new();
        for (r, m) in &self.spans {
            if text.get(r.clone()) == Some(m.text.as_str()) && !result.contains(m) {
                result.push(m.clone());
            }
        }
        result
    }

    pub fn erase(&self, ui: &mut Ui<'_>, editor: &Response) {
        let Some(cursor) = ui.text_selection(editor).filter(|s| s.range().is_empty()) else {
            return;
        };
        let back = ui.key_pressed_on(editor, Key::Backspace);
        if !back && !ui.key_pressed_on(editor, Key::Delete) {
            return;
        }
        for (span, _) in &self.spans {
            let mut range = span.clone();
            if self.source.as_bytes().get(range.end) == Some(&b' ') {
                range.end += 1;
            }
            if (back && (cursor.caret == range.end || cursor.caret == span.end))
                || (!back && cursor.caret == range.start)
            {
                ui.take_key(if back { Key::Backspace } else { Key::Delete });
                ui.replace_text(editor, range, "");
                return;
            }
        }
    }
}

fn label(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(48)
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        "未命名成员".into()
    } else {
        clean
    }
}

/// 从头像菜单或资料卡调用；始终以触发事件所在窗口定位，不能回退主窗。
pub fn mention(chat: &mut Chat, ui: &mut Ui<'_>, sender_id: i64, name: &str) {
    let Some(index) = windows::index(chat, ui.window()) else {
        return;
    };
    let room = &mut chat.rooms[index];
    if !room.group || sender_id <= 1 {
        return;
    }
    room.draft.queued_mention = Some(Mention {
        user_id: sender_id,
        text: format!("@{}", label(name)),
    });
    *windows::focus(chat, ui.window()) = true;
    ui.request_repaint();
}

pub fn insert(ui: &mut Ui<'_>, editor: &Response, draft: &mut Draft, mut member: Mention) {
    let Some(selection) = ui.text_selection(editor) else {
        return;
    };
    let mut range = selection.range();
    if range.is_empty() && draft.text[..range.start].ends_with('@') {
        range.start -= 1;
    }
    // 协议以可见文本寻址，不能让不同账号共用同一个标签。
    if draft
        .tags
        .spans
        .iter()
        .any(|(_, m)| m.text == member.text && m.user_id != member.user_id)
    {
        member.text = format!("{}（{}）", member.text, member.user_id);
    }
    let replacement = format!("{} ", member.text);
    let start = range.start;
    let mut after = draft.text.clone();
    after.replace_range(range.clone(), &replacement);
    draft.tags.sync(&after);
    draft.tags.source = after;
    draft
        .tags
        .spans
        .push((start..start + member.text.len(), member));
    draft.tags.spans.sort_by_key(|(r, _)| r.start);
    ui.replace_text(editor, range, &replacement);
    ui.focus(editor);
}

#[derive(Default, Clone)]
struct Picker {
    query: String,
    selected: usize,
    composing: bool,
}

pub fn open(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    if !chat.rooms[index].group {
        return;
    }
    if let Err(error) = directory::load_members(chat, index, false) {
        ui.toast(error).warning();
    }
    ui.open_dialog(("mention", chat.rooms[index].id));
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, editor: &Response) -> bool {
    let key = ("mention", chat.rooms[index].id);
    if !ui.is_dialog_open(key) {
        return false;
    }
    ui.dialog(key).title("@ 群成员").children(|ui| {
        let mut state = ui.local(key, Picker::default);
        let blocked = state.composing
            || !ui.input().preedit.is_empty()
            || !ui.input().text.is_empty()
            || !ui.window_focused();
        let search = ui
            .text_input(&mut state.query)
            .autofocus()
            .clearable()
            .aria_label("搜索群成员")
            .placeholder("群名片、昵称、QQ 号或 all")
            .response();
        state.composing = !ui.input().preedit.is_empty();
        if search.changed() {
            state.selected = 0;
        }
        let query = state.query.trim().to_lowercase();
        let mut items = Vec::new();
        if !query.is_empty() && ("全体成员".contains(&query) || "all" == query) {
            items.push((1, "全体成员".to_string()));
        }
        for member in directory::members(chat, index) {
            if member.id > 1 && member.matches_search(&query) {
                items.push((member.id, label(member.name())));
            }
        }
        let len = items.len();
        state.selected = state.selected.min(len.saturating_sub(1));
        let mut choose = None;
        if !blocked && search.focused() && len > 0 {
            if ui.key_pressed_on(&search, Key::Down) {
                state.selected = (state.selected + 1) % len;
            }
            if ui.key_pressed_on(&search, Key::Up) {
                state.selected = (state.selected + len - 1) % len;
            }
            if search.submitted() {
                choose = Some(state.selected);
            }
        }
        let loading = directory::loading(chat, index);
        if len == 0 {
            ui.text(if loading {
                "正在获取群成员…"
            } else {
                "没有匹配的成员"
            })
            .muted();
        } else {
            let page = if ui.window_size().1 < 600.0 { 4 } else { 6 };
            let start = state.selected / page * page;
            ui.column().gap(3).w_fill().children(|ui| {
                for (i, (id, name)) in items.iter().enumerate().skip(start).take(page) {
                    let title = if *id == 1 {
                        "@ 全体成员".into()
                    } else {
                        format!("{} · {id}", name.chars().take(12).collect::<String>())
                    };
                    if ui
                        .button(title)
                        .w_fill()
                        .when(i == state.selected, |b| b.primary())
                        .when(i != state.selected, |b| b.ghost())
                        .clicked()
                    {
                        choose = Some(i);
                    }
                }
            });
            if len > page {
                ui.row().w_fill().items_center().children(|ui| {
                    if ui.button("上一页").small().disabled(start == 0).clicked() {
                        state.selected = start.saturating_sub(page);
                        ui.focus(&search);
                    }
                    ui.spacer();
                    ui.text(format_args!(
                        "{} / {}",
                        start / page + 1,
                        len.div_ceil(page)
                    ))
                    .muted();
                    ui.spacer();
                    if ui
                        .button("下一页")
                        .small()
                        .disabled(start + page >= len)
                        .clicked()
                    {
                        state.selected = start + page;
                        ui.focus(&search);
                    }
                });
            }
        }
        ui.row().w_fill().items_center().children(|ui| {
            if ui.button("刷新成员").small().disabled(loading).clicked() {
                if let Err(error) = directory::load_members(chat, index, true) {
                    ui.toast(error).warning();
                }
                ui.focus(&search);
            }
            ui.spacer();
            if ui.button("取消").small().clicked() {
                ui.close_dialog(key);
            }
        });
        ui.local_mut(key, Picker::default, |s| *s = state);
        if let Some((id, name)) = choose.and_then(|i| items.get(i)) {
            insert(
                ui,
                editor,
                &mut chat.rooms[index].draft,
                Mention {
                    user_id: *id,
                    text: format!("@{name}"),
                },
            );
            ui.close_dialog(key);
        }
    });
    !ui.is_dialog_open(key)
}
