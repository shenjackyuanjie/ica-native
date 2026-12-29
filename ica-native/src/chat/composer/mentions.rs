//! 只有显式选择的成员才能生成协议提及；手打同名字符串不会补回已删除的身份。
use crate::chat::composer::mention_search::MentionQuery;
use crate::chat::composer::{Draft, Mention};
use crate::{app::windows, directory, model::Chat};
use cpui::{Align, CursorIcon, Key, Place, Response, Side, Ui};
use std::ops::Range;

/// 正文中已显式选中的成员提及及其 UTF-8 字节范围。
///
/// `spans` 里的身份来自头像、资料卡或成员候选的显式选择，或对该选择的持久化恢复；不会把后来
/// 手打的同名字符串升级为提及。`source` 是上次同步的正文快照，用来在正文变化后平移或解绑范围。
/// 只有范围仍恰好等于标签文本的项会随消息发出。
#[derive(Default)]
pub struct Tags {
    source: String,
    pub spans: Vec<(Range<usize>, Mention)>,
}

impl Tags {
    /// 从草稿恢复已保存的提及：忽略无有效用户、未以 `@` 开头或文本恰为 `@` 的项，
    /// 再按标签字面文本在正文中登记互不重叠的出现位置。
    ///
    /// 这是对本地已保存身份的恢复，不做成员目录核验，也不会为手打文本凭空创建提及。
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

    /// 根据新正文重定位显式提及；范围按 UTF-8 字节计，只有标签文本本身未被改动的项才能保留。
    ///
    /// 在标签之前或之后的纯编辑会平移其位置，编辑穿过标签内容就解除该身份绑定；
    /// 最终还会逐项核对当前范围文本。全部失效时清空快照，等待后续重新选择。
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

    /// 生成发送投影：只收集当前正文范围内文本仍匹配的标签，并按提及身份去重。
    /// 没有绑定身份的裸 `@名字` 不在 `spans` 中，因此不会进入结果。
    pub fn outgoing(&self, text: &str) -> Vec<Mention> {
        let mut result = Vec::new();
        for (r, m) in &self.spans {
            if text.get(r.clone()) == Some(m.text.as_str()) && !result.contains(m) {
                result.push(m.clone());
            }
        }
        result
    }

    /// 光标折叠在显式标签边界时，让一次退格/删除连同紧邻的尾随空格吞掉整个标签，避免残留半截身份。
    /// 不满足光标条件或当前选择非空时不消费按键，交还普通文本编辑器处理。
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
///
/// 只有群聊且 `sender_id` 大于 1 才会排队插入，身份在这一刻固定；
/// 昵称清理掉控制字符、双向控制符并压缩空白后成为显示标签，真正的文本替换等输入法结束后再做。
pub fn mention(chat: &mut Chat, ui: &mut Ui<'_>, sender_id: i64, name: &str) {
    let Some(index) = windows::index(chat, ui.window()) else {
        return;
    };
    let room = &mut chat.rooms[index];
    if !room.group || sender_id <= 1 || room.draft.edit_in_flight() {
        return;
    }
    room.draft.queued_mention = Some(Mention {
        user_id: sender_id,
        text: format!("@{}", label(name)),
    });
    *windows::focus(chat, ui.window()) = true;
    ui.request_repaint();
}

/// 把选中的成员插入当前光标/选区；紧邻光标的 `@` 一并替换，标签后留一个空格。
///
/// 若正文已经用同一显示文本绑定了别的账号，就给新标签追加 `（用户 ID）` 以保持协议可区分；
/// 先同步旧范围，再登记新标签的显示文本范围（不含尾随空格）并保持范围按起点排列。
/// 编辑器没有可用文本选择时不做任何修改。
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
    open: bool,
    focus_search: bool,
    query: String,
    selected: Option<i64>,
    composing: bool,
    from_at: bool,
    admins_first: bool,
}

const ROW_HEIGHT: f32 = 34.0;

struct Row {
    id: i64,
    id_text: String,
    name: String,
    is_all: bool,
}

/// Electron 只对群主、管理员展示“全体成员”，普通成员不能 @全体。
fn can_at_all(chat: &Chat, index: usize) -> bool {
    let Some(room) = chat.rooms.get(index) else {
        return false;
    };
    let Some(uid) = chat.account_uid(room.account) else {
        return false;
    };
    directory::members(chat, index)
        .iter()
        .any(|member| member.id == uid && member.role_rank() > 0)
}

fn candidates(
    chat: &Chat,
    index: usize,
    query: &MentionQuery,
    show_all: bool,
    admins_first: bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    // Electron 的全体成员条目 id 为 0；ica 协议用 1 表示全体，这里搜索仍按 0 匹配。
    if show_all && query.matches("全体成员", "0") {
        rows.push(Row {
            id: 1,
            id_text: "0".into(),
            name: "全体成员".into(),
            is_all: true,
        });
    }
    for member in directory::members(chat, index) {
        if member.id <= 1 {
            continue;
        }
        let id_text = member.id.to_string();
        // 群名片、昵称和备注经常不是同一个称呼；搜索时同时检查 Bridge 提供的
        // 全部身份字段，显示名称仍沿用群名片优先的规则。
        if query.matches(member.name(), &id_text)
            || query.matches(&member.nickname, &id_text)
            || query.matches(&member.card, &id_text)
            || query.matches(&member.remark, &id_text)
            || query.matches(&member.title, &id_text)
        {
            rows.push(Row {
                id: member.id,
                id_text,
                name: label(member.name()),
                is_all: false,
            });
        }
    }
    if !admins_first {
        let start = usize::from(rows.first().is_some_and(|row| row.is_all));
        rows[start..].sort_by_cached_key(|row| (row.name.to_lowercase(), row.id));
    }
    rows
}

pub fn open(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, from_at: bool) {
    if !chat.rooms[index].group {
        return;
    }
    if let Err(error) = directory::retry_members(chat, index, true) {
        ui.toast(error).warning();
    }
    let key = ("mention", chat.rooms[index].id);
    let admins_first = chat.preferences.committed_reading().mention_admins_first;
    // 每次打开都从空查询和第一行开始，与 Electron SearchInput 关闭时清空一致。
    ui.local_mut(key, Picker::default, |state| {
        *state = Picker {
            open: true,
            focus_search: true,
            from_at,
            admins_first,
            ..Picker::default()
        };
    });
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, editor: &Response) -> bool {
    let key = ("mention", chat.rooms[index].id);
    let mut state = ui.local(key, Picker::default);
    if !state.open || !chat.rooms[index].group {
        return false;
    }
    let anchor = editor.rect();
    let (window_width, window_height) = ui.window_size();
    let width = (window_width - 24.0).clamp(1.0, 380.0);
    let available_height = anchor.y.max(window_height - anchor.bottom());
    let place = Place::Anchored {
        anchor,
        side: Side::Top,
        align: Align::Start,
    };
    let fresh = state.focus_search;
    let ((), panel) = ui
        .overlay_for(editor, place)
        .w(width)
        .p(8)
        .gap(6)
        .bg_surface()
        .bordered()
        .rounded_md()
        .children_with_response(|ui| {
            let blocked = state.composing
                || !ui.input().preedit.is_empty()
                || !ui.input().text.is_empty()
                || !ui.window_focused();
            let was_empty = state.query.is_empty();
            let search = ui
                .text_input(&mut state.query)
                .w_fill()
                .clearable()
                .aria_label("搜索群成员")
                .placeholder("群名片、昵称、QQ 号或拼音")
                .response();
            if std::mem::take(&mut state.focus_search) {
                ui.focus(&search);
            }
            if !blocked && ui.take_key(Key::Escape) {
                state.open = false;
                ui.focus(editor);
                return;
            }
            state.composing = !ui.input().preedit.is_empty();
            let mut reset_scroll = false;
            if search.changed() {
                state.selected = None;
                reset_scroll = true;
            }
            let query = MentionQuery::new(&state.query);
            let roster = directory::roster_view(chat, directory::Key::of(&chat.rooms[index]));
            let loading = roster.state == directory::RosterState::Loading;
            let failed = roster.state == directory::RosterState::Failed;
            let loaded = roster.state == directory::RosterState::Loaded;
            // 只有已成功加载的成员缓存才能确认当前用户权限；刷新中/失败/缺失时不提供全体成员。
            let rows = candidates(
                chat,
                index,
                &query,
                loaded && can_at_all(chat, index),
                state.admins_first,
            );
            let count = rows.iter().filter(|row| !row.is_all).count();
            let mut admins_changed = false;
            ui.row().w_fill().items_center().children(|ui| {
                admins_changed = ui
                    .checkbox(
                        &mut state.admins_first,
                        crate::app::i18n::text(ui).mention_admins_first,
                    )
                    .changed();
                ui.spacer();
                ui.text(format!("{count} 位成员")).text_sm().muted();
            });
            if admins_changed {
                state.selected = None;
                reset_scroll = true;
                ui.focus(&search);
            }
            let len = rows.len();
            // 与 Electron 的 nomatchQuickAt 一致：手打 @ 后搜索无结果时收起弹窗，
            // 把查询原文留在输入框里继续编辑；快捷键或按钮打开的弹窗保持显示无结果。
            if !blocked
                && rows.is_empty()
                && loaded
                && state.from_at
                && !state.query.is_empty()
                && let Some(selection) = ui.text_selection(editor)
            {
                ui.replace_text(editor, selection.range(), &state.query);
                ui.focus(editor);
                state.open = false;
                return;
            }
            // 选中项绑定成员 ID，成员刷新重排或权限变化时不按旧下标误选他人；
            // 旧 ID 突然消失时本帧不确认，下一帧再从首行恢复。
            let previous = state.selected;
            let mut selected = previous.and_then(|id| rows.iter().position(|row| row.id == id));
            let mut stale = false;
            if selected.is_none() {
                if previous.is_some() && !reset_scroll {
                    stale = true;
                    reset_scroll = true;
                }
                state.selected = rows.first().map(|row| row.id);
                if !stale {
                    selected = (!rows.is_empty()).then_some(0);
                }
            }
            let mut choose = None;
            let mut reveal = false;
            if !blocked && search.focused() && len > 0 {
                let current = selected.unwrap_or(0);
                if ui.key_pressed_on(&search, Key::Down) {
                    let next = (current + 1) % len;
                    state.selected = Some(rows[next].id);
                    selected = Some(next);
                    reveal = true;
                }
                if ui.key_pressed_on(&search, Key::Up) {
                    let next = (current + len - 1) % len;
                    state.selected = Some(rows[next].id);
                    selected = Some(next);
                    reveal = true;
                }
                if search.submitted() && !stale {
                    choose = selected;
                }
            }
            if !blocked
                && search.focused()
                && was_empty
                && ui.key_pressed_on(&search, Key::Backspace)
            {
                state.open = false;
                ui.focus(editor);
                return;
            }
            if !rows.is_empty() && (loading || failed) {
                let message = if loading {
                    "正在获取群成员…"
                } else {
                    roster.error.unwrap_or("获取群成员失败，请重新打开重试")
                };
                ui.text(message).text_sm().muted();
            }
            if rows.is_empty() {
                let message = if loading {
                    "正在获取群成员…"
                } else if failed {
                    roster.error.unwrap_or("获取群成员失败，请重新打开重试")
                } else {
                    "没有匹配的成员"
                };
                ui.text(message).muted();
            } else {
                let max_rows = ((available_height - 110.0) / ROW_HEIGHT)
                    .floor()
                    .clamp(1.0, 14.0) as usize;
                let height = len.min(max_rows) as f32 * ROW_HEIGHT;
                let account = chat.rooms[index].account;
                let theme = ui.theme();
                let list = ui
                    .list(len)
                    .h(height)
                    .row_height(ROW_HEIGHT)
                    .row_key(|i| rows[i].id)
                    .show(|ui, i| {
                        let row = &rows[i];
                        let is_selected = Some(i) == selected;
                        let aria = if row.is_all {
                            row.name.clone()
                        } else {
                            format!("{} · {}", row.name, row.id_text)
                        };
                        let (hit, response) = ui
                            .row()
                            .w_fill()
                            .h(ROW_HEIGHT)
                            .px(8)
                            .gap(8)
                            .items_center()
                            .rounded(6)
                            .when(is_selected, |s| {
                                s.bg(theme.background.mix(theme.accent, 0.14))
                            })
                            .hover(|s| s.bg(theme.background.mix(theme.accent, 0.08)))
                            .active(|s| s.bg(theme.background.mix(theme.accent, 0.16)))
                            .children_with_response(|ui| {
                                if !row.is_all {
                                    crate::chat::shell::contact_avatar(
                                        ui, chat, account, row.id, false, &row.name, 24.0,
                                    );
                                }
                                ui.text(&row.name)
                                    .text_sm()
                                    .when(is_selected, |t| t.font_medium())
                                    .truncate()
                                    .w_fill();
                                if !row.is_all {
                                    ui.text(&row.id_text).text_sm().muted().tabular_nums(true);
                                }
                                ui.button("")
                                    .link()
                                    .absolute()
                                    .inset(0)
                                    .aria_label(&aria)
                                    .response()
                            });
                        if response.hovered() {
                            ui.set_cursor(CursorIcon::Pointer);
                        }
                        if hit.clicked() || response.clicked() {
                            choose = Some(i);
                        }
                    });
                if reset_scroll {
                    ui.set_top_row(&list, 0, 0);
                } else if reveal && let Some(index) = selected {
                    ui.scroll_to_row(&list, index);
                }
            }
            if let Some(row) = choose.and_then(|i| rows.get(i)) {
                insert(
                    ui,
                    editor,
                    &mut chat.rooms[index].draft,
                    Mention {
                        user_id: row.id,
                        text: format!("@{}", row.name),
                    },
                );
                state.open = false;
            }
        });
    let rect = panel.rect();
    if !fresh
        && rect.w > 0.0
        && (ui.input().pressed || ui.input().secondary)
        && ui.pointer().is_some_and(|(x, y)| {
            x < rect.x || x >= rect.right() || y < rect.y || y >= rect.bottom()
        })
    {
        state.open = false;
    }
    if !state.open {
        ui.request_repaint();
    }
    let open = state.open;
    ui.local_mut(key, Picker::default, |saved| *saved = state);
    open
}
