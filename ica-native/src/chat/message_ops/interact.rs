//! 互动：表情回应、猜拳、骰子、戳一戳与窗口抖动。

use cpui::Ui;
use serde_json::json;

use crate::chat::message_ops::dialogs;
use crate::ica::IcaCommand;
use crate::model::{Chat, Message, Reaction};

pub fn toggle_reaction(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    message_id: u64,
    emoji_id: &str,
    kind: u8,
) {
    if chat.is_read_only() {
        ui.toast("只读历史库不能发送表情回应").warning();
        return;
    }
    let Some(pos) = chat.rooms[index]
        .messages
        .iter()
        .position(|m| m.id == message_id && !m.system && !m.hidden)
    else {
        return;
    };
    let remote_msg = chat.rooms[index].messages[pos].remote_id.clone();
    let existing = chat.rooms[index].messages[pos]
        .reactions
        .iter()
        .position(|r| r.id == emoji_id && r.kind == kind);
    let next_set =
        existing.is_none_or(|idx| !chat.rooms[index].messages[pos].reactions[idx].clicked);

    if chat.bridge.is_some() && !remote_msg.is_empty() {
        let remote_room = chat.rooms[index].remote_id;
        if !chat.submit_to_room(
            index,
            IcaCommand::SocketApiCall {
                event: "setMessageReaction".into(),
                args: vec![json!({
                    "roomId": remote_room,
                    "messageId": remote_msg,
                    "id": emoji_id,
                    "type": kind,
                    "set": next_set,
                })],
                expect_ack: true,
            },
        ) {
            ui.toast("发送表情回应失败").warning();
            return;
        }
    }

    let reactions = &mut chat.rooms[index].messages[pos].reactions;
    if let Some(idx) = existing {
        if next_set {
            reactions[idx].clicked = true;
            reactions[idx].count += 1;
        } else {
            reactions[idx].clicked = false;
            reactions[idx].count = reactions[idx].count.saturating_sub(1);
            if reactions[idx].count == 0 {
                reactions.remove(idx);
            }
        }
    } else if next_set {
        reactions.push(Reaction {
            id: emoji_id.to_owned(),
            kind,
            count: 1,
            clicked: true,
        });
    }
}

pub fn open_reaction(chat: &mut Chat, index: usize, message_id: u64) {
    if let Some(room) = chat.rooms.get_mut(index)
        && room.messages.iter().any(|m| m.id == message_id)
    {
        room.selection.reaction = Some(dialogs::ReactionDialog {
            local_id: message_id,
            opening: true,
        });
    }
}

pub fn send_rps(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, choice: u8) {
    let choice = choice.clamp(1, 3);
    if chat.bridge.is_some() {
        let remote_id = chat.rooms[index].remote_id;
        if chat.submit_to_room(
            index,
            IcaCommand::SendRawMessage {
                room_id: remote_id,
                content: json!([{"type": "rps", "data": {"id": choice}}]),
            },
        ) {
            ui.toast("已请求发送猜拳");
        } else {
            ui.toast("猜拳请求未提交").warning();
        }
    } else if chat.is_demo() {
        let label = match choice {
            1 => "布",
            2 => "剪刀",
            _ => "石头",
        };
        chat.send_at(
            index,
            Message {
                text: format!("[猜拳: {label}]"),
                raw_msg: Some(json!([{"type": "rps", "data": {"id": choice}}])),
                ..Default::default()
            },
        );
    } else {
        ui.toast("只读历史库不能发送消息").warning();
    }
}

pub fn send_dice(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, value: u8) {
    let value = value.clamp(1, 6);
    if chat.bridge.is_some() {
        let remote_id = chat.rooms[index].remote_id;
        if chat.submit_to_room(
            index,
            IcaCommand::SendRawMessage {
                room_id: remote_id,
                content: json!([{"type": "dice", "data": {"id": value}}]),
            },
        ) {
            ui.toast("已请求掷骰子");
        } else {
            ui.toast("骰子请求未提交").warning();
        }
    } else if chat.is_demo() {
        chat.send_at(
            index,
            Message {
                text: format!("[骰子: {value}]"),
                raw_msg: Some(json!([{"type": "dice", "data": {"id": value}}])),
                ..Default::default()
            },
        );
    } else {
        ui.toast("只读历史库不能发送消息").warning();
    }
}

/// 发送新版 QLottie 互动表情；经典协议元素仍由 `send_rps`/`send_dice` 保留。
///
/// 114 是新版猜拳，358 是新版骰子。结果编号由超级表情映射按 Electron 的
/// `randomList` 规则生成，Bridge 收到整串标记后再还原为市场表情元素。
pub fn send_superface(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, face_id: u16, label: &str) {
    let Some(content) = crate::chat::superface::content(face_id) else {
        ui.toast("当前互动表情不可用").warning();
        return;
    };
    if chat.bridge.is_some() {
        let remote_id = chat.rooms[index].remote_id;
        let payload = json!([{"type": "text", "data": {"text": content}}]);
        if chat.submit_to_room(
            index,
            IcaCommand::SendRawMessage {
                room_id: remote_id,
                content: payload,
            },
        ) {
            ui.toast(format!("已请求发送{label}"));
        } else {
            ui.toast(format!("{label}请求未提交")).warning();
        }
    } else if chat.is_demo() {
        let raw = content.clone();
        chat.send_at(
            index,
            Message {
                text: content,
                raw_msg: Some(json!([{"type": "text", "data": {"text": raw}}])),
                ..Default::default()
            },
        );
    } else {
        ui.toast("只读历史库不能发送消息").warning();
    }
}

pub fn send_shake(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    if chat.bridge.is_some() {
        let remote_id = chat.rooms[index].remote_id;
        if chat.submit_to_room(
            index,
            IcaCommand::SendRawMessage {
                room_id: remote_id,
                content: json!([{"type": "shake"}]),
            },
        ) {
            chat.desktop.trigger_shake();
            ui.toast("已请求发送窗口抖动");
        } else {
            ui.toast("窗口抖动请求未提交").warning();
        }
    } else if chat.is_demo() {
        chat.send_at(
            index,
            Message {
                text: "[窗口抖动]".into(),
                raw_msg: Some(json!([{"type": "shake"}])),
                ..Default::default()
            },
        );
        chat.desktop.trigger_shake();
        ui.toast("窗口抖动");
    } else {
        ui.toast("只读历史库不能发送窗口抖动").warning();
    }
}

pub fn send_poke(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, target_id: i64, name: &str) {
    if target_id <= 1 {
        return;
    }
    if chat.is_read_only() {
        ui.toast("只读历史库不能戳一戳").warning();
        return;
    }
    if chat.is_demo() {
        ui.toast(format!("已戳一戳 {name}（演示）"));
        return;
    }
    // Bridge 的统一戳一戳命令同时覆盖群聊和私聊：私聊由核心层把会话号
    // 归一为两个相同的正用户号，不能绕过命令直接调用未注册的 `sendPoke`。
    let ok = chat
        .dispatch(index, |room_id| IcaCommand::SendGroupPoke {
            room_id,
            target_id,
        })
        .is_ok();
    if ok {
        ui.toast(format!("已请求戳一戳 {name}"));
    } else {
        ui.toast("戳一戳请求未提交").warning();
    }
}
