//! 成员用账号内的协议房间号匹配，切换搜索不会重建或丢弃未载入的成员。

use std::collections::HashSet;

use cpui::{IconName, Ui};

use crate::{chat_groups::ChatGroup, model::Room};

pub fn show(
    ui: &mut Ui<'_>,
    rooms: &[Room],
    account: usize,
    group: &ChatGroup,
    search: &mut String,
) -> Option<i64> {
    let changed = ui
        .text_input(search)
        .w_fill()
        .icon(IconName::Search)
        .clearable()
        .placeholder("搜索会话名称或编号")
        .aria_label("搜索分组成员")
        .response()
        .changed();
    let query = search.trim().to_lowercase();
    let mut missing: HashSet<_> = group.rooms.iter().copied().collect();
    let mut rows = Vec::new();
    for room in rooms
        .iter()
        .filter(|r| r.account == account && r.remote_id != 0)
    {
        let id = room.remote_id;
        let included = missing.remove(&id);
        if query.is_empty()
            || room.name.to_lowercase().contains(&query)
            || id.to_string().contains(&query)
        {
            rows.push((id, room.name.as_str(), room.group, included));
        }
    }
    for &id in &group.rooms {
        if missing.remove(&id) && (query.is_empty() || id.to_string().contains(&query)) {
            rows.push((id, "", id < 0, true));
        }
    }
    if rows.is_empty() {
        ui.column().fill().center().children(|ui| {
            ui.text("没有匹配的会话").muted();
        });
        return None;
    }
    let mut toggle = None;
    let list = ui
        .list(rows.len())
        .fill()
        .row_height(34.)
        .row_key(|i| rows[i].0)
        .show(|ui, i| {
            let (id, name, is_group, included) = rows[i];
            let name = if name.is_empty() {
                id.to_string()
            } else {
                name.to_owned()
            };
            let automatic = !is_group && group.include_all_personal;
            let kind = if automatic {
                "自动"
            } else if is_group {
                "群聊"
            } else {
                "私聊"
            };
            let mut checked = included || automatic;
            let short: String = name.chars().take(14).collect();
            let suffix = if short.len() < name.len() { "…" } else { "" };
            if ui
                .checkbox(&mut checked, format!("{kind} · {short}{suffix}"))
                .aria_label(&name)
                .disabled(automatic)
                .tooltip(format!("{name} · {id}"))
                .changed()
            {
                toggle = Some(id);
            }
        });
    if changed {
        ui.set_top_row(&list, 0, 0);
    }
    toggle
}
