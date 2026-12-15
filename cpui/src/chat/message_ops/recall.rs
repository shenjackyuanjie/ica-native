//! 撤回、删除、隐藏与加一：本地多选批量与延时撤回都从这里发命令。

use std::collections::HashSet;
use std::time::{Duration, Instant};

use cpui::Ui;
use serde_json::json;

use crate::chat::message_ops::{Action, DelayedRecall, dialogs, events};
use crate::ica::{IcaCommand, types::message::DeleteMessage};
use crate::model::Chat;

pub fn plus_one(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64) {
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system && !m.hidden)
        .cloned()
    else {
        return;
    };
    if chat.bridge.is_some()
        && let Some(raw) = &msg.raw_msg
    {
        let content = match raw {
            serde_json::Value::Array(_) => raw.clone(),
            serde_json::Value::Object(_) => json!([raw]),
            _ => serde_json::Value::Null,
        };
        if !content.is_null() {
            let remote_id = chat.rooms[index].remote_id;
            let account_uid = chat.account_uid(chat.rooms[index].account);
            if chat.send_command(
                account_uid,
                IcaCommand::SendRawMessage {
                    room_id: remote_id,
                    content,
                },
            ) {
                ui.toast("已 +1");
                return;
            }
        }
    }
    let mut clone = msg;
    clone.id = 0;
    clone.remote_id.clear();
    clone.quote = None;
    clone.quote_author = None;
    clone.quote_id = None;
    let saved_reply = chat.rooms[index].reply.take();
    if chat.send_at(index, clone) {
        ui.toast("已 +1");
    } else {
        ui.toast("该消息暂不支持 +1").warning();
    }
    chat.rooms[index].reply = saved_reply;
}

pub fn recall_one(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message_id: u64) {
    let Some(msg) = chat.rooms[index]
        .messages
        .iter()
        .find(|m| m.id == message_id && !m.system)
        .filter(|m| !m.visibility.deleted)
        .cloned()
    else {
        return;
    };
    if chat.is_read_only() {
        ui.toast("只读历史库不能撤回消息").warning();
        return;
    }
    if chat.is_demo() {
        if let Some(m) = chat.rooms[index]
            .messages
            .iter_mut()
            .find(|m| m.id == message_id)
        {
            m.mark_recalled(Some(crate::ica::types::message::RecallInfo {
                time: Some(chrono::Utc::now().timestamp_millis()),
                operator: "我".into(),
            }));
        }
        chat.rooms[index].lookup.invalidate();
        ui.toast("已撤回消息");
        return;
    }
    if msg.remote_id.is_empty() {
        ui.toast("该消息缺少远端 ID，无法撤回").warning();
        return;
    }
    let remote_room = chat.rooms[index].remote_id;
    let account_uid = chat.account_uid(chat.rooms[index].account);
    let remote_msg = msg.remote_id.clone();
    if chat.send_command(
        account_uid,
        IcaCommand::DeleteMessage(DeleteMessage::new(remote_room, remote_msg.clone())),
    ) {
        chat.rooms[index].selection.extra.pending.insert(
            remote_msg,
            events::Pending {
                local: msg.id,
                action: Action::Recall,
                edit: String::new(),
                rollback: None,
                needs_fetch: false,
                fetching: false,
            },
        );
        ui.toast("已提交撤回请求");
    } else {
        ui.toast("撤回请求发送失败").warning();
    }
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
    let remote_room = chat.rooms[index].remote_id;
    let account = chat.rooms[index].account;
    let remote_id = msg.remote_id.clone();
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
    if hide {
        if let Some(bridge) = chat.bridge.as_mut() {
            bridge.hide_local_redaction(account, remote_room, &remote_id, &mut chat.rooms[index]);
        }
        chat.rooms[index].lookup.invalidate();
        crate::bridge::messages::sync_subtitle(&mut chat.rooms[index]);
        crate::app::storage::mark_local(chat, account, &remote_id, "hideMessage");
        chat.rooms[index].selection.extra.pending.insert(
            remote_id.clone(),
            events::Pending {
                local: msg.id,
                action: Action::Hide,
                edit: String::new(),
                rollback: Some(Box::new(rollback)),
                needs_fetch: false,
                fetching: false,
            },
        );
        ui.toast("已隐藏消息");
    } else {
        if let Some(bridge) = chat.bridge.as_mut() {
            bridge.reveal_local(account, remote_room, &remote_id);
        }
        crate::app::storage::mark_local(chat, account, &remote_id, "revealMessage");
        let needs_fetch = !msg.has_payload();
        if !needs_fetch
            && let Some(message) = chat.rooms[index]
                .messages
                .iter_mut()
                .find(|message| message.id == msg.id)
        {
            message.set_visibility(crate::model::Visibility {
                reveal: true,
                ..message.visibility
            });
            chat.rooms[index].lookup.invalidate();
            crate::bridge::messages::sync_subtitle(&mut chat.rooms[index]);
        }
        chat.rooms[index].selection.extra.pending.insert(
            remote_id.clone(),
            events::Pending {
                local: msg.id,
                action: Action::Reveal,
                edit: String::new(),
                rollback: Some(Box::new(rollback)),
                needs_fetch,
                fetching: false,
            },
        );
        if needs_fetch && events::start_reveal_fetch(chat, index, &remote_id) {
            ui.toast("正在恢复显示…");
        } else {
            ui.toast(if needs_fetch {
                "恢复显示失败：无法获取原消息内容，请稍后重试"
            } else {
                "已恢复显示"
            });
        }
    }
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
        if msg.remote_id.is_empty() {
            ui.toast("该消息缺少远端 ID，无法显示").warning();
            return;
        }
        let account = chat.rooms[index].account;
        let remote_room = chat.rooms[index].remote_id;
        let remote_id = msg.remote_id.clone();
        let command_id = remote_id.clone();
        if let Err(error) = chat.dispatch(index, move |room_id| IcaCommand::RevealMessage {
            room_id,
            message_id: command_id,
        }) {
            ui.toast(format!("显示请求发送失败：{error}")).warning();
            return;
        }
        let rollback = events::capture_rollback(&chat.rooms[index], &msg);
        if let Some(bridge) = chat.bridge.as_mut() {
            bridge.reveal_local(account, remote_room, &remote_id);
        }
        if let Some(message) = chat.rooms[index].messages.get_mut(row)
            && message.show_recalled()
        {
            chat.rooms[index].lookup.invalidate();
            crate::bridge::messages::sync_subtitle(&mut chat.rooms[index]);
        }
        crate::app::storage::mark_local(chat, account, &remote_id, "revealMessage");
        chat.rooms[index].selection.extra.pending.insert(
            remote_id,
            events::Pending {
                local: msg.id,
                action: Action::Reveal,
                edit: String::new(),
                rollback: Some(Box::new(rollback)),
                needs_fetch: false,
                fetching: false,
            },
        );
    } else if let Some(message) = chat.rooms[index].messages.get_mut(row)
        && message.show_recalled()
    {
        chat.rooms[index].lookup.invalidate();
        crate::bridge::messages::sync_subtitle(&mut chat.rooms[index]);
    }
}
