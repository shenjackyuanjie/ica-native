//! 定位只推进当前窗口的当前会话。在线优先用内存命中与 fetchMessagesAround 定点加载，
//! 离线或旧桥不支持时回退逐页加载；默认每五页暂停，可切为连续定位。

use serde::Deserialize;
use serde_json::{Value, json};

use crate::ica::{BridgeEvent, IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Room};
use cpui::Ui;

use super::{UnreadResolve, next_request_id};

/// 一次定位要找回的可见消息；使用本地显示 ID、协议 ID 或“从某条末尾向前数”的快照描述。
///
/// `Unread` 的 `last` 在首次解析时锁定为当时末尾消息的本地 ID，之后只统计不晚于该行、
/// 非系统/隐藏且非本人发送的消息；`Local` 与 `Remote` 都不命中系统占位或隐藏占位。
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Unread { count: usize, last: Option<u64> },
    Local(u64),
    Remote(String),
}

impl Target {
    fn position(&mut self, room: &Room) -> Option<usize> {
        match self {
            Self::Unread { count, last } => {
                let tail = *last.get_or_insert(room.messages.last()?.id);
                let end = room.messages.iter().rposition(|m| m.id == tail)?;
                room.messages[..=end]
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, message)| !message.system && !message.hidden && !message.mine)
                    .nth(count.saturating_sub(1))
                    .map(|(index, _)| index)
            }
            Self::Local(id) => room
                .messages
                .iter()
                .position(|m| m.id == *id && !m.system && !m.hidden),
            Self::Remote(remote_id) => room.messages.iter().position(|m| {
                !remote_id.is_empty() && m.remote_id == *remote_id && !m.system && !m.hidden
            }),
        }
    }
}

/// 已发出的 `fetchMessagesAround` 定点加载凭据；记录请求号、目标协议消息 ID 与发起时的账号/房间/代际。
/// 回包只在连接代际未变且本地/协议房间均一致时尝试合并；代际或房间身份不符、解析或合并失败
/// 就交回逐页定位，有效页里找不到目标则直接报告失败，不能把页塞进新账号的房间。
pub struct AroundRequest {
    pub request_id: u64,
    pub account: usize,
    pub local_room_id: i64,
    pub remote_room: i64,
    pub message_id: String,
    pub generation: u64,
}

/// 从指定房间开始定位：内存已有可见目标就立即跳转并清掉旧状态，否则登记 [`Seek`]。
///
/// 仅在线且目标是远端 ID 时先发一次 `fetchMessagesAround` 定点加载；离线、旧桥失败或其它目标
/// 不等待网络，由 [`advance`] 驱动已有历史逐页加载。下标无效时无操作，重复定位替换先前状态。
pub fn start(chat: &mut Chat, index: usize, target: Target) {
    if chat.rooms.get(index).is_none() {
        return;
    }
    let mut seek = Seek::new(target);
    let hit = chat.rooms.get_mut(index).and_then(|room| {
        let pos = seek.target.position(room)?;
        Some((room.id, room.messages[pos].id))
    });
    if let Some((room_id, message_id)) = hit {
        chat.history.jump_to_message(room_id, message_id);
        if let Some(room) = chat.rooms.get_mut(index) {
            room.lookup.seek = None;
        }
        return;
    }
    if matches!(seek.target, Target::Remote(_)) && chat.is_live() {
        request_around(chat, index, &mut seek);
    }
    if let Some(room) = chat.rooms.get_mut(index) {
        room.lookup.seek = Some(seek);
    }
}

fn request_around(chat: &mut Chat, index: usize, seek: &mut Seek) -> bool {
    let Some(room) = chat.rooms.get(index) else {
        return false;
    };
    let Target::Remote(message_id) = seek.target.clone() else {
        return false;
    };
    let account = room.account;
    let local_room_id = room.id;
    let remote_room = room.remote_id;
    if remote_room == 0 || message_id.is_empty() || chat.bridge.is_none() {
        return false;
    }
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    let request_id = next_request_id();
    let target = message_id.clone();
    let sent = chat
        .dispatch(index, move |room_id| IcaCommand::SocketApiCallTracked {
            event: "fetchMessagesAround".into(),
            args: vec![json!(room_id), json!(target), json!(20), json!(20)],
            expect_ack: true,
            request_id,
        })
        .is_ok();
    if !sent {
        return false;
    }
    seek.around = Some(AroundRequest {
        request_id,
        account,
        local_room_id,
        remote_room,
        message_id,
        generation,
    });
    true
}

#[derive(PartialEq, Eq)]
enum Mode {
    Batch,
    Paused,
    Continuous,
}

/// 单次定位的续航状态：目标、已加载页数、当前是否暂停，以及最多一个定点加载请求。
/// 它只借用已有房间，不拥有消息；找到目标、用户取消、到达最早记录或无法前进时由调用方清除。
pub struct Seek {
    target: Target,
    before: Option<u64>,
    pages: usize,
    mode: Mode,
    around: Option<AroundRequest>,
    gap: Option<GapFill>,
}

#[derive(Clone)]
struct GapFill {
    marker_local: u64,
    after_remote: String,
}

impl Seek {
    pub fn new(target: Target) -> Self {
        Self {
            target,
            before: None,
            pages: 0,
            mode: Mode::Batch,
            around: None,
            gap: None,
        }
    }
}

/// 从历史列表的缺口继续向当前消息方向补齐；每次定点拉取一段，直到碰到缺口后的已加载消息。
pub fn start_gap(chat: &mut Chat, index: usize) -> bool {
    let Some(room) = chat.rooms.get(index) else {
        return false;
    };
    let Some(gap_index) = room
        .messages
        .iter()
        .position(|message| room.lookup.gap_before(message.id))
    else {
        return false;
    };
    let Some(before) = gap_index.checked_sub(1).and_then(|i| room.messages.get(i)) else {
        return false;
    };
    let Some(after) = room.messages.get(gap_index) else {
        return false;
    };
    if before.remote_id.is_empty() || after.remote_id.is_empty() {
        return false;
    }
    let mut seek = Seek::new(Target::Remote(before.remote_id.clone()));
    seek.gap = Some(GapFill {
        marker_local: after.id,
        after_remote: after.remote_id.clone(),
    });
    if !request_around(chat, index, &mut seek) {
        return false;
    }
    chat.rooms[index].lookup.seek = Some(seek);
    true
}

/// 绘制定位进度并推进当前房间的 [`Seek`]；每帧先取走状态，使找到目标、到顶、取消或异常都能立即停止。
///
/// 定点请求在途时只显示进度；否则若目标已出现就跳转并消费状态，若没有更早记录或页首不再变化则告警结束。
/// 批量模式每加载五页暂停，用户可选继续加载五页、改为持续定位或取消；需要加载时递增页数并请求前一页。
pub fn advance(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let room = &mut chat.rooms[index];
    let Some(mut seek) = room.lookup.seek.take() else {
        return;
    };
    let pending = seek.around.is_some();
    if !pending && seek.gap.is_none() && !room.loading && seek.mode != Mode::Paused {
        if let Some(pos) = seek.target.position(room) {
            let m = &room.messages[pos];
            chat.history.jump_to_message(room.id, m.id);
            ui.request_repaint();
            return;
        }
        if !room.has_older {
            ui.toast("已到最早记录，未找到目标").warning();
            return;
        }
        let first = room.messages.first().map(|m| m.id);
        if seek.pages > 0 && first == seek.before {
            ui.toast("未能加载更早的记录，请重新定位").warning();
            return;
        }
        if seek.mode == Mode::Batch && seek.pages > 0 && seek.pages.is_multiple_of(5) {
            seek.mode = Mode::Paused;
        }
    }
    let mut cancel = false;
    ui.row()
        .w_fill()
        .px(10)
        .gap(6)
        .items_center()
        .h(38)
        .children(|ui| {
            let label = if pending {
                "正在定位…".to_owned()
            } else if seek.mode == Mode::Paused {
                format!("已加载 {} 页", seek.pages)
            } else if seek.mode == Mode::Continuous {
                format!("持续定位中 · 第 {} 页", seek.pages.max(1))
            } else {
                "正在定位…".to_owned()
            };
            ui.text(label).text_sm().muted().truncate();
            if !pending
                && seek.mode == Mode::Paused
                && ui
                    .button("继续定位")
                    .small()
                    .tooltip("再加载 5 页")
                    .clicked()
            {
                seek.mode = Mode::Batch;
            }
            if !pending
                && seek.mode != Mode::Continuous
                && ui
                    .button("一直定位")
                    .small()
                    .primary()
                    .tooltip("逐页查找到目标或最早记录，可随时取消")
                    .clicked()
            {
                seek.mode = Mode::Continuous;
            }
            ui.spacer();
            cancel = ui.button("取消定位").ghost().small().clicked();
        });
    if cancel {
        ui.request_repaint();
        return;
    }
    let load = !pending && seek.gap.is_none() && !room.loading && seek.mode != Mode::Paused;
    if load {
        seek.before = room.messages.first().map(|m| m.id);
        seek.pages += 1;
    }
    room.lookup.seek = Some(seek);
    if load {
        chat.load_older_at(index);
        ui.request_repaint();
    }
}

fn event_account(chat: &Chat, uin: i64, event: &BridgeEvent) -> Option<usize> {
    if let Ok(account) = event.bridge_key.parse::<usize>() {
        return Some(account);
    }
    chat.rooms
        .iter()
        .find(|room| chat.account_uid(room.account) == Some(uin))
        .map(|room| room.account)
}

/// 接收 `socketApiResponse` 与对应的 `socketApiCall` 失败回执，结算本模块发出的定点加载或未读解析。
///
/// 只处理存在匹配在途请求的账号；请求号在场时还要相等，并核对发起时的房间身份与 Bridge 代际。
/// 有效附近页合并后定位目标，无权威未读 ID、请求失败或旧代际则回退相应定位状态；迟到和无关事件不动模型。
pub fn on_event(chat: &mut Chat, uin: i64, event: &BridgeEvent) {
    let name = event.name();
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    let Some(account) = event_account(chat, uin, event) else {
        return;
    };
    if name == "socketApiResponse" {
        match data["event"].as_str() {
            Some("fetchMessagesAround") => handle_around_response(chat, account, data),
            Some("resolveUnreadTargetMessageId") => handle_unread_response(chat, account, data),
            _ => {}
        }
    } else if name == "commandFailed" && data["kind"].as_str() == Some("socketApiCall") {
        let request_id = data["requestId"].as_u64();
        match data["event"].as_str() {
            Some("fetchMessagesAround") => fallback_around(chat, account, request_id),
            Some("resolveUnreadTargetMessageId") => {
                fallback_unread(chat, account, request_id);
            }
            _ => {}
        }
    }
}

fn take_around(
    chat: &mut Chat,
    account: usize,
    request_id: Option<u64>,
) -> Option<(usize, AroundRequest)> {
    for index in 0..chat.rooms.len() {
        if chat.rooms[index].account != account {
            continue;
        }
        let matches = chat.rooms[index]
            .lookup
            .seek
            .as_ref()
            .and_then(|seek| seek.around.as_ref())
            .is_some_and(|request| {
                request.account == account && request_id.is_none_or(|id| request.request_id == id)
            });
        if !matches {
            continue;
        }
        let request = chat.rooms[index]
            .lookup
            .seek
            .as_mut()
            .and_then(|seek| seek.around.take())?;
        return Some((index, request));
    }
    None
}

fn parse_around_ack(data: &Value) -> Option<Vec<WireMessage>> {
    let raw = data.get("ack")?.as_array()?;
    let items = if raw.len() == 1 && raw[0].is_array() {
        raw[0].as_array()?
    } else {
        raw
    };
    let mut page = Vec::new();
    for item in items {
        if let Ok(message) = WireMessage::deserialize(item) {
            page.push(message);
        }
    }
    Some(page)
}

fn handle_around_response(chat: &mut Chat, account: usize, data: &Value) {
    let Some((index, request)) = take_around(chat, account, data["requestId"].as_u64()) else {
        return;
    };
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    if generation != request.generation
        || chat.rooms[index].id != request.local_room_id
        || chat.rooms[index].remote_id != request.remote_room
    {
        fallback_after_around(chat, index);
        return;
    }
    let Some(page) = parse_around_ack(data) else {
        fallback_after_around(chat, index);
        return;
    };
    let gap_reached_after = chat.rooms[index]
        .lookup
        .seek
        .as_ref()
        .and_then(|seek| seek.gap.as_ref())
        .is_some_and(|gap| {
            page.iter()
                .any(|message| message.msg_id == gap.after_remote)
        });
    if page.is_empty()
        || !page
            .iter()
            .any(|message| message.msg_id == request.message_id)
    {
        chat.rooms[index].lookup.seek = None;
        chat.status = "找不到该消息".into();
        return;
    }
    let merged = chat.bridge.as_mut().is_some_and(|bridge| {
        bridge.merge_around(
            &mut chat.rooms,
            account,
            request.local_room_id,
            request.remote_room,
            page,
        )
    });
    if !merged {
        fallback_after_around(chat, index);
        return;
    }
    let gap = chat.rooms[index]
        .lookup
        .seek
        .as_ref()
        .and_then(|seek| seek.gap.clone());
    if let Some(gap) = gap {
        let Some(mut seek) = chat.rooms[index].lookup.seek.take() else {
            return;
        };
        if gap_reached_after {
            chat.rooms[index].lookup.clear_gap_before(gap.marker_local);
            seek.gap = None;
            return;
        }
        let next_anchor = chat.rooms[index]
            .messages
            .iter()
            .position(|message| message.id == gap.marker_local)
            .and_then(|marker| marker.checked_sub(1))
            .and_then(|message_index| chat.rooms[index].messages.get(message_index))
            .map(|message| message.remote_id.clone())
            .filter(|remote| !remote.is_empty());
        let Some(next_anchor) = next_anchor else {
            chat.status = "中间历史无法继续加载，请重新定位".into();
            return;
        };
        seek.target = Target::Remote(next_anchor);
        if request_around(chat, index, &mut seek) {
            chat.rooms[index].lookup.seek = Some(seek);
        } else {
            chat.status = "中间历史加载失败，请点击缺口重试".into();
        }
        return;
    }
    let Some(mut seek) = chat.rooms[index].lookup.seek.take() else {
        return;
    };
    let Some(pos) = seek.target.position(&chat.rooms[index]) else {
        chat.rooms[index].lookup.seek = None;
        chat.status = "目标消息不可见或已不存在".into();
        return;
    };
    let room_id = chat.rooms[index].id;
    let message_id = chat.rooms[index].messages[pos].id;
    chat.history.jump_to_message(room_id, message_id);
    chat.rooms[index].lookup.seek = None;
}

fn fallback_around(chat: &mut Chat, account: usize, request_id: Option<u64>) {
    let Some((index, _)) = take_around(chat, account, request_id) else {
        return;
    };
    fallback_after_around(chat, index);
}

fn fallback_after_around(chat: &mut Chat, index: usize) {
    if let Some(room) = chat.rooms.get_mut(index) {
        if room
            .lookup
            .seek
            .as_ref()
            .is_some_and(|seek| seek.gap.is_some())
        {
            room.lookup.seek = None;
            chat.status = "中间历史加载失败，请点击缺口重试".into();
            return;
        }
        if let Some(seek) = room.lookup.seek.as_mut() {
            seek.around = None;
            seek.mode = Mode::Batch;
        }
    }
}

fn take_unread_resolve(
    chat: &mut Chat,
    account: usize,
    request_id: Option<u64>,
) -> Option<(usize, UnreadResolve)> {
    for index in 0..chat.rooms.len() {
        if chat.rooms[index].account != account {
            continue;
        }
        let matches = chat.rooms[index]
            .lookup
            .unread_resolve
            .as_ref()
            .is_some_and(|pending| {
                pending.account == account && request_id.is_none_or(|id| pending.request_id == id)
            });
        if !matches {
            continue;
        }
        let pending = chat.rooms[index].lookup.unread_resolve.take()?;
        return Some((index, pending));
    }
    None
}

fn ack_first_scalar(value: &Value) -> Option<&Value> {
    if let Some(items) = value.as_array() {
        for item in items {
            if let Some(found) = ack_first_scalar(item) {
                return Some(found);
            }
        }
        return None;
    }
    Some(value)
}

fn ack_message_id(data: &Value) -> Option<String> {
    let ack = data.get("ack")?;
    match ack_first_scalar(ack)? {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

fn handle_unread_response(chat: &mut Chat, account: usize, data: &Value) {
    let Some((index, pending)) = take_unread_resolve(chat, account, data["requestId"].as_u64())
    else {
        return;
    };
    let generation = chat
        .bridge
        .as_ref()
        .map_or(0, |bridge| bridge.generation(account));
    if generation != pending.generation {
        if pending.locate {
            fallback_unread_seek(chat, index, &pending);
        }
        return;
    }
    if chat.rooms[index].id != pending.local_room_id
        || chat.rooms[index].remote_id != pending.remote_room
    {
        return;
    }
    if let Some(target) = ack_message_id(data) {
        chat.rooms[index].lookup.unread_target = Some(target.clone());
        if pending.locate {
            start(chat, index, Target::Remote(target));
        }
    } else if pending.locate {
        fallback_unread_seek(chat, index, &pending);
    }
}

fn fallback_unread(chat: &mut Chat, account: usize, request_id: Option<u64>) {
    let Some((index, pending)) = take_unread_resolve(chat, account, request_id) else {
        return;
    };
    if pending.locate {
        fallback_unread_seek(chat, index, &pending);
    }
}

fn fallback_unread_seek(chat: &mut Chat, index: usize, pending: &UnreadResolve) {
    if let Some(room) = chat.rooms.get_mut(index) {
        room.lookup.seek = Some(Seek::new(Target::Unread {
            count: pending.unread_count,
            last: pending.last,
        }));
    }
}
