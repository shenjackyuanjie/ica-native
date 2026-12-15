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
        .filter(|m| !m.recalled)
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
            m.text = "消息已撤回".into();
            m.system = true;
            m.recalled = true;
            m.recall_info = Some(crate::ica::types::message::RecallInfo {
                time: Some(chrono::Utc::now().timestamp_millis()),
                operator: "我".into(),
            });
            m.quote = None;
            m.quote_author = None;
            m.quote_id = None;
            m.reply_files.clear();
            m.images.clear();
            m.downloads.clear();
            m.forward = None;
            m.file = None;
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
        .find(|m| m.id == message_id && !m.system && !m.hidden)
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
    // 回包不带 roomId：同一账号同时只允许一批删除在途，回执才能对上绑定的房间与请求。
    if chat
        .rooms
        .iter()
        .any(|room| room.account == account && !room.selection.extra.pending_deletes.is_empty())
    {
        ui.toast("上一批删除还在确认中，请稍候再试").warning();
        return;
    }
    let ids = remote_ids.clone();
    if let Err(error) = chat.dispatch(index, move |room_id| IcaCommand::SocketApiCall {
        event: "removeMessages".into(),
        args: vec![json!({ "roomId": room_id, "messageIds": ids })],
        expect_ack: true,
    }) {
        ui.toast(format!("删除消息请求发送失败：{error}")).warning();
        return;
    }
    chat.rooms[index]
        .selection
        .extra
        .pending_deletes
        .insert(remote_room, remote_ids);
    ui.toast("已提交删除消息请求");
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
            m.hidden = hide;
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
    let account_uid = chat.account_uid(chat.rooms[index].account);
    let remote_id = msg.remote_id.clone();
    let cmd = if hide {
        IcaCommand::HideMessage {
            room_id: remote_room,
            message_id: remote_id.clone(),
        }
    } else {
        IcaCommand::RevealMessage {
            room_id: remote_room,
            message_id: remote_id.clone(),
        }
    };
    if chat.send_command(account_uid, cmd) {
        chat.rooms[index].selection.extra.pending.insert(
            remote_id,
            events::Pending {
                local: msg.id,
                action: if hide { Action::Hide } else { Action::Reveal },
                edit: String::new(),
            },
        );
        ui.toast(if hide {
            "已提交隐藏请求"
        } else {
            "已提交恢复显示请求"
        });
    } else {
        ui.toast("操作发送失败").warning();
    }
}
