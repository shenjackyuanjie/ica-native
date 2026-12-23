//! 撤回、删除与隐藏：本地多选批量与延时撤回都从这里发命令。

use std::collections::HashSet;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use cpui::Ui;
use serde_json::json;

use crate::chat::history::RecallPermission;
use crate::chat::message_ops::{Action, DelayedRecall, dialogs, events};
use crate::ica::{IcaCommand, types::message::DeleteMessage};
use crate::model::Chat;

#[cfg(test)]
#[path = "tests/recall.rs"]
mod tests;

pub fn recall_one(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64) {
    let room = &chat.rooms[index];
    let permission = room
        .messages
        .iter()
        .find(|message| message.id == message_id)
        .ok_or("该消息已不可用")
        .and_then(|message| RecallPermission::new(chat, room).check(message));
    if let Err(error) = permission.and_then(|()| submit_recall(chat, index, message_id)) {
        ui.toast(error).warning();
        return;
    }
    ui.toast(if chat.is_demo() {
        "离线演示：已在本地撤回消息"
    } else {
        "已提交撤回请求"
    });
}

fn batch_ids(chat: &Chat, index: usize) -> impl Iterator<Item = u64> + '_ {
    let room = &chat.rooms[index];
    let permission = RecallPermission::new(chat, room);
    room.messages
        .iter()
        .filter(move |message| {
            room.selection.selected(message.id) && permission.check(message).is_ok()
        })
        .map(|message| message.id)
}

pub fn batch_count(chat: &Chat, index: usize) -> usize {
    batch_ids(chat, index).count()
}

pub fn recall_batch(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    // 确认时按当前选择、消息状态和角色重新取交集，不复用窗口显示时的计划。
    let ids: Vec<_> = batch_ids(chat, index).collect();
    if ids.is_empty() {
        ui.toast("当前没有可撤回的所选消息，未执行撤回").warning();
        return;
    }
    let skipped = chat.rooms[index].selection.ids.len() - ids.len();
    let mut submitted = 0;
    for id in &ids {
        if submit_recall(chat, index, *id).is_ok() {
            submitted += 1;
        }
    }
    let failed = ids.len() - submitted;
    let mut result = if chat.is_demo() {
        format!("离线演示：已在本地撤回 {submitted} 条消息")
    } else if submitted == 0 {
        "未提交任何撤回请求".to_owned()
    } else {
        format!("已提交 {submitted} 条撤回请求，结果以服务端为准")
    };
    if skipped > 0 {
        let _ = write!(result, "，{skipped} 条不可撤回");
    }
    if failed > 0 {
        let _ = write!(result, "，{failed} 条未能提交");
        ui.toast(result).warning();
    } else {
        ui.toast(result);
    }
    chat.rooms[index].selection.ids.clear();
}

fn submit_recall(chat: &mut Chat, index: usize, message_id: u64) -> Result<(), &'static str> {
    if chat.is_demo() {
        let room = &mut chat.rooms[index];
        let message = room
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
            .ok_or("该消息已不可用")?;
        message.mark_recalled(Some(crate::ica::types::message::RecallInfo {
            time: Some(chrono::Utc::now().timestamp_millis()),
            operator: "我".into(),
        }));
        room.lookup.invalidate();
        return Ok(());
    }
    let remote_msg = chat.rooms[index]
        .messages
        .iter()
        .find(|message| message.id == message_id)
        .ok_or("该消息已不可用")?
        .remote_id
        .clone();
    chat.dispatch(index, |room_id| {
        IcaCommand::DeleteMessage(DeleteMessage::new(room_id, remote_msg.clone()))
    })?;
    chat.rooms[index].selection.extra.pending.insert(
        remote_msg,
        events::Pending {
            local: message_id,
            action: Action::Recall,
            edit: String::new(),
            rollback: None,
            needs_fetch: false,
            fetching: false,
        },
    );
    Ok(())
}

pub fn schedule_recall(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    message_id: u64,
    delay_secs: u64,
) {
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system && !m.hidden && !m.visibility.deleted)
        .cloned()
    else {
        return;
    };
    let preview: String = msg.text.chars().take(18).collect();
    chat.rooms[index]
        .selection
        .delayed
        .retain(|d| d.local_id != message_id);
    chat.rooms[index].selection.delayed.push(DelayedRecall {
        local_id: message_id,
        remote_id: msg.remote_id,
        deadline: Instant::now() + Duration::from_secs(delay_secs),
        preview,
    });
    ui.toast(format!("已预约 {delay_secs} 秒后撤回"));
}

pub fn request_delete_one(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.selection.dialog = Some(dialogs::ConfirmDialog {
            local: message_id,
            kind: dialogs::ConfirmKind::DeleteSingle(message_id),
            opening: true,
        });
    }
}

pub fn request_recall_one(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.selection.dialog = Some(dialogs::ConfirmDialog {
            local: message_id,
            kind: dialogs::ConfirmKind::RecallSingle(message_id),
            opening: true,
        });
    }
}

pub fn execute_delete_ids(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, local_ids: &[u64]) {
    if chat.is_read_only() {
        ui.toast("只读历史库不能删除消息").warning();
        return;
    }
    if chat.is_demo() {
        let id_set: HashSet<u64> = local_ids.iter().copied().collect();
        chat.rooms[index]
            .messages
            .retain(|m| !id_set.contains(&m.id));
        chat.rooms[index].lookup.invalidate();
        ui.toast(format!("已删除 {} 条消息", id_set.len()));
        return;
    }
    let remote_room = chat.rooms[index].remote_id;
    let account = chat.rooms[index].account;
    let remote_ids: Vec<String> = chat.rooms[index]
        .messages
        .iter()
        .filter(|m| local_ids.contains(&m.id) && !m.remote_id.is_empty())
        .map(|m| m.remote_id.clone())
        .collect();
    if remote_ids.is_empty() {
        ui.toast("所选消息缺少远端 ID，无法删除").warning();
        return;
    }
    // 同一房间只允许一批删除在途；不同房间/账号用 requestId 精确关联，不再靠遍历房间反查。
    if !chat.rooms[index].selection.extra.pending_deletes.is_empty() {
        ui.toast("上一批删除还在确认中，请稍候再试").warning();
        return;
    }
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    let request_id = events::next_delete_request();
    let ids = remote_ids.clone();
    if let Err(error) = chat.dispatch(index, move |room_id| IcaCommand::SocketApiCallTracked {
        event: "removeMessages".into(),
        args: vec![json!({ "roomId": room_id, "messageIds": ids })],
        expect_ack: true,
        request_id,
    }) {
        ui.toast(format!("删除消息请求发送失败：{error}")).warning();
        return;
    }
    let local_room_id = chat.rooms[index].id;
    chat.rooms[index].selection.extra.pending_deletes.insert(
        remote_room,
        events::PendingDelete {
            request_id: Some(request_id),
            local_room_id,
            remote_room,
            message_ids: remote_ids,
            generation,
        },
    );
    ui.toast("已提交删除消息请求");
}

/// 从此条标为未读：在线优先用 Bridge markMessageUnread 的权威未读数；离线/失败保留本地估算兜底。
pub fn mark_unread(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64) {
    let Some((position, msg)) = chat.rooms[index]
        .messages
        .iter()
        .enumerate()
        .find(|(_, message)| message.id == message_id)
        .map(|(position, message)| (position, message.clone()))
    else {
        return;
    };
    let fallback_count = chat.rooms[index]
        .messages
        .len()
        .saturating_sub(position)
        .max(1);
    if !chat.is_live() || msg.remote_id.is_empty() {
        chat.rooms[index].mirror.changed();
        chat.rooms[index].manual_unread = true;
        chat.rooms[index].unread = fallback_count;
        ui.toast(format!("已从此条标为未读（{fallback_count} 条）"));
        return;
    }
    let account = chat.rooms[index].account;
    let local_room_id = chat.rooms[index].id;
    let remote_room = chat.rooms[index].remote_id;
    let remote_id = msg.remote_id.clone();
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    let request_id = crate::chat::lookup::next_request_id();
    let command_id = remote_id.clone();
    let sent = chat.dispatch(index, move |room_id| IcaCommand::SocketApiCallTracked {
        event: "markMessageUnread".into(),
        args: vec![json!(room_id), json!(command_id)],
        expect_ack: true,
        request_id,
    });
    if sent.is_err() {
        chat.rooms[index].mirror.changed();
        chat.rooms[index].manual_unread = true;
        chat.rooms[index].unread = fallback_count;
        ui.toast(format!("已从此条标为未读（{fallback_count} 条）"));
        return;
    }
    chat.rooms[index].selection.extra.mark_unread.insert(
        request_id,
        events::MarkUnreadRequest {
            local_room_id,
            remote_room,
            generation,
            fallback_count,
        },
    );
    ui.toast("正在向服务端标记未读…");
}

pub fn set_hidden(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64, hide: bool) {
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id)
        .cloned()
    else {
        return;
    };
    if chat.is_read_only() {
        ui.toast("只读历史库不能隐藏或恢复消息").warning();
        return;
    }
    if chat.is_demo() {
        if let Some(m) = chat.rooms[index]
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
        {
            m.set_visibility(crate::model::Visibility {
                hide,
                reveal: !hide,
                ..m.visibility
            });
        }
        chat.rooms[index].lookup.invalidate();
        ui.toast(if hide {
            "已隐藏消息"
        } else {
            "已恢复显示"
        });
        return;
    }
    if msg.remote_id.is_empty() {
        ui.toast("该消息缺少远端 ID").warning();
        return;
    }
    let remote_id = msg.remote_id.clone();
    if chat.rooms[index]
        .selection
        .extra
        .pending
        .get(&remote_id)
        .is_some_and(|p| matches!(p.action, Action::Hide | Action::Reveal))
    {
        ui.toast("正在更新此消息，请稍后再试");
        return;
    }
    let command_id = remote_id.clone();
    let sent = if hide {
        chat.dispatch(index, move |room_id| IcaCommand::HideMessage {
            room_id,
            message_id: command_id,
        })
    } else {
        chat.dispatch(index, move |room_id| IcaCommand::RevealMessage {
            room_id,
            message_id: command_id,
        })
    };
    if let Err(error) = sent {
        ui.toast(format!("操作发送失败：{error}")).warning();
        return;
    }
    let rollback = events::capture_rollback(&chat.rooms[index], &msg);
    let needs_fetch = !hide && !msg.has_payload();
    if let Some(bridge) = chat.bridge.as_mut() {
        bridge.stage_visibility(&mut chat.rooms[index], &remote_id, !hide);
    }
    chat.rooms[index].selection.extra.pending.insert(
        remote_id,
        events::Pending {
            local: msg.id,
            action: if hide { Action::Hide } else { Action::Reveal },
            edit: String::new(),
            rollback: Some(Box::new(rollback)),
            needs_fetch,
            fetching: false,
        },
    );
    ui.toast(if hide {
        "已隐藏消息"
    } else if needs_fetch {
        "正在恢复显示…"
    } else {
        "已恢复显示"
    });
}

/// 防撤回「显示」：与原版一致立即恢复本地原文，发送失败时按同一套回滚提示恢复撤回状态。
pub fn reveal_recalled(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, row: usize) {
    let Some(msg) = chat
        .rooms
        .get(index)
        .and_then(|room| room.messages.get(row))
        .cloned()
    else {
        return;
    };
    if chat.is_live() {
        if msg.can_reveal_recall() {
            set_hidden(ui, chat, index, msg.id, false);
        }
    } else if let Some(message) = chat.rooms[index].messages.get_mut(row)
        && message.show_recalled()
    {
        chat.rooms[index].lookup.invalidate();
        crate::bridge::messages::sync_subtitle(&mut chat.rooms[index]);
    }
}

/// 已显示的撤回消息再次隐藏时，只恢复“消息已撤回”占位，不发送 hideMessage。
pub fn hide_revealed_recall(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, row: usize) {
    let Some(message) = chat
        .rooms
        .get(index)
        .and_then(|room| room.messages.get(row))
    else {
        return;
    };
    if !message.visibility.deleted || !message.visibility.reveal || message.hidden {
        return;
    }
    if chat.is_read_only() {
        ui.toast("只读历史库不能隐藏或恢复消息").warning();
        return;
    }
    if chat.is_demo() {
        if let Some(message) = chat.rooms[index].messages.get_mut(row) {
            message.set_visibility(crate::model::Visibility {
                deleted: true,
                reveal: false,
                hide: false,
                ..message.visibility
            });
        }
    } else {
        let remote_id = message.remote_id.clone();
        // 「显示」会先通过 stage_visibility 乐观显示，再等待服务端 messageVisibilityResult。
        // 若此时恢复占位会清掉 Redactions 的 pending，确认回执便无法提交显示决定；服务端却
        // 已记住 reveal=true，后续刷新可能重新显示。因此把该操作视同对同一条消息的显隐更新，
        // 等在途请求结算后再允许恢复。
        if chat.rooms[index]
            .selection
            .extra
            .pending
            .get(&remote_id)
            .is_some_and(|p| matches!(p.action, Action::Hide | Action::Reveal))
        {
            ui.toast("正在更新此消息，请稍后再试").warning();
            return;
        }
        let Some(bridge) = chat.bridge.as_mut() else {
            return;
        };
        let Some(room) = chat.rooms.get_mut(index) else {
            return;
        };
        if !bridge.restore_recalled(room, &remote_id) {
            ui.toast("无法恢复撤回占位，请稍后重试").warning();
            return;
        }
    }
    chat.rooms[index].lookup.invalidate();
    crate::bridge::messages::sync_subtitle(&mut chat.rooms[index]);
    ui.toast("已恢复为撤回消息");
}
