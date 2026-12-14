//! 所有视图状态只在 UI 线程变更。先按独立连接定位账号，再在账号内定位协议会话。

use crate::bridge::{Bridge, Conversation, Session, Update, messages};
use crate::ica::{
    BridgeEvent, BridgeEventKind as Event,
    types::{
        message::{At, Message as WireMessage, NewMessage},
        room::Room as WireRoom,
    },
};
use crate::model::Room;
use crate::{chat_groups::ChatGroup, groups::Groups};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

// 排序时同时携带原始字段，避免每个会话都重新遍历整份快照。
fn room_updates(data: &Value, full: bool) -> Option<Vec<(WireRoom, &Value)>> {
    let rows = if full {
        data.as_array()?.as_slice()
    } else {
        std::slice::from_ref(data)
    };
    rows.iter()
        .map(|raw| Some((WireRoom::deserialize(raw).ok()?, raw)))
        .collect()
}

impl Bridge {
    fn reset_features(&mut self, account: usize, removed: bool) {
        self.updates.retain(|update| match update {
            Update::Event(owner, _) | Update::Incoming(owner, _) | Update::Reset(owner, _) => {
                *owner != account
            }
        });
        self.raw_events.retain(|(owner, _, _)| *owner != account);
        self.updates.push(Update::Reset(account, removed));
    }

    fn stop_account(
        &mut self,
        account: usize,
        rooms: &mut Vec<Room>,
        selected: &mut usize,
        groups: &mut Groups,
    ) {
        let current = rooms.get(*selected).map(|r| r.id);
        self.sessions.remove(&account);
        self.loader.cancel(account, rooms);
        self.avatars.cancel(account);
        self.reset_features(account, true);
        groups.remove_account(account);
        rooms.retain(|r| r.account != account);
        self.media_changed = true;
        if rooms.is_empty() {
            rooms.push(Room::default());
        }
        *selected = rooms
            .iter()
            .position(|r| Some(r.id) == current)
            .unwrap_or(0);
    }

    pub fn apply(
        &mut self,
        event: BridgeEvent,
        rooms: &mut Vec<Room>,
        selected: &mut usize,
        status: &mut String,
        groups: &mut Groups,
    ) {
        let Ok(account) = event.bridge_key.parse::<usize>() else {
            return;
        };
        let Some(session) = self.sessions.get_mut(&account) else {
            return;
        };
        // 服务认证并不等同于确认当前登录账号。先到的列表和消息只允许
        // 在同一登录身份确认后、按原顺序进入视图，不能写到上一次登录的房间。
        let ready = session.ready && session.identity_confirmed;
        if !ready
            && matches!(
                event.kind,
                Event::SetAllRooms(_)
                    | Event::SetAllChatGroups(_)
                    | Event::SetSystemMessages(_)
                    | Event::SendAddRequest(_)
                    | Event::HandleRequest(_)
                    | Event::UpdateRoom(_)
                    | Event::SetMessages(_)
                    | Event::AppendOlderMessages(_)
                    | Event::AddMessage(_)
                    | Event::DeleteMessage(_)
                    | Event::HideMessage(_)
                    | Event::RevealMessage(_)
                    | Event::RenewMessage(_)
                    | Event::SyncRead(_)
            )
        {
            if session.waiting.len() >= 128 {
                self.stop_account(account, rooms, selected, groups);
                *status = format!("账号 {account} · 身份未确认，暂存已满，请重新启动连接");
            } else {
                session.waiting.push(event);
            }
            return;
        }
        // 会话快照由本模块完整消费，其他功能不需要再暂存一份全量 JSON。
        let raw = ((ready || matches!(event.kind, Event::OnlineData(_)))
            && !matches!(event.kind, Event::SetAllRooms(_) | Event::UpdateRoom(_)))
        .then(|| event.clone());
        self.apply_event(account, ready, event, rooms, selected, status, groups);
        if let Some(ev) = raw
            && let Some(uin) = self.account_uid(account)
        {
            self.push_raw_event(account, uin, ev);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_event(
        &mut self,
        account: usize,
        ready: bool,
        event: BridgeEvent,
        rooms: &mut Vec<Room>,
        selected: &mut usize,
        status: &mut String,
        groups: &mut Groups,
    ) {
        let multiple = self.sessions.len() > 1;
        let Some(session) = self.sessions.get_mut(&account) else {
            return;
        };
        let selected_id = rooms.get(*selected).map(|r| r.id);
        // 识别来源后分发异步响应，禁止把上次登录的操作结果交给当前 UI。
        let route = ready
            && matches!(
                event.name(),
                "contactsPartResponse"
                    | "contactsPartFailed"
                    | "groupMembersResponse"
                    | "groupAnnouncementsResponse"
                    | "groupAnnouncementsFailed"
                    | "groupBanRequested"
                    | "groupAnnouncementActionDone"
                    | "groupAnnouncementActionFailed"
                    | "forwardMessagesResponse"
                    | "forwardMessagesFailed"
                    | "commandFailed"
                    | "searchMessagesResponse"
                    | "memberHistoryResponse"
                    | "editSendResult"
                    | "fileManagerResponse"
                    | "socketApiResponse"
                    | "groupFileUploadCompleted"
                    | "voiceSendResult"
                    | "deleteMessage"
                    | "hideMessage"
                    | "revealMessage"
                    | "setMessages"
                    | "appendOlderMessages"
                    | "addMessage"
                    | "renewMessage"
            );
        let selected_account = rooms.get(*selected).map(|r| r.account);
        let payload = event.payload();
        let data = payload.get(0).unwrap_or(payload);
        let mut refresh = false;
        let mut notice = |text: &str| *status = format!("账号 {account} · {text}");
        // 连接状态属于单个账号，不能用最后一个事件覆盖其他窗口。
        let mut connection = |session: &mut Session, text: &'static str| {
            session.connection = text;
            if selected_account.is_none_or(|a| a == 0) {
                notice(text);
            }
        };
        match &event.kind {
            Event::Message(_) => match data.as_str() {
                Some("authSucceed") => {
                    session.ready = true;
                    refresh = true;
                    connection(session, "认证成功");
                }
                Some("authFailed") => {
                    session.disconnect(account, rooms);
                    connection(session, "认证失败，请检查 Bridge 配置");
                }
                Some("authRequired") => {
                    session.disconnect(account, rooms);
                    connection(session, "等待认证");
                }
                _ => {}
            },
            Event::AuthSucceed(_) | Event::SetOnline(_) => {
                session.ready = true;
                refresh = true;
                connection(session, "已连接");
            }
            Event::OnlineData(_) => {
                let identity = data.get("uin").and_then(Value::as_i64).filter(|&id| id > 0);
                session.identity_confirmed = identity.is_some();
                if let Some(user) = identity
                    && session.user.replace(user).is_some_and(|prev| prev != user)
                {
                    // 回推不携带登录代际。丢弃该通道并停止它，避免旧 ACK 写入新账号同号房间。
                    self.stop_account(account, rooms, selected, groups);
                    notice("登录账号已变更，该连接已停止，请重新启动连接");
                    return;
                }
                if let Some(online) = data.get("online").and_then(Value::as_bool) {
                    if online {
                        session.ready = true;
                        connection(session, "在线");
                    } else {
                        session.disconnect(account, rooms);
                        connection(session, "离线");
                    }
                    refresh = true;
                }
            }
            Event::SocketConnecting(_) | Event::SocketReconnecting(_) | Event::RequireAuth(_) => {
                if matches!(event.kind, Event::SocketConnecting(_)) {
                    session.rotate();
                }
                session.disconnect(account, rooms);
                connection(session, "连接中");
            }
            Event::AuthFailed(_)
            | Event::RequestSetup(_)
            | Event::SetOffline(_)
            | Event::SocketDisconnected(_)
            | Event::SocketConnectFailed(_)
            | Event::SocketReconnectExhausted(_)
            | Event::Fatal(_) => {
                session.disconnect(account, rooms);
                connection(
                    session,
                    match &event.kind {
                        Event::AuthFailed(_) => "认证失败，请检查 Bridge 配置",
                        Event::SocketDisconnected(_) | Event::SocketConnectFailed(_) => {
                            "连接中断，等待重新连接"
                        }
                        Event::SocketReconnectExhausted(_) => "重连已达上限，请检查服务并重新启动",
                        Event::SetOffline(_) => "当前账号离线，等待重新登录",
                        Event::RequestSetup(_) => "服务端尚未配置，请完成设置后重新启动",
                        _ => "连接不可用，请检查服务及配置",
                    },
                );
            }
            Event::BridgeProtocolMismatch(_) => {
                connection(session, "协议版本不匹配，请核对客户端及 Bridge 版本");
            }
            Event::LoginVerify(_)
            | Event::LoginQrcode(_)
            | Event::LoginSmsCode(_)
            | Event::LoginSlider(_) => connection(session, "需在服务端完成登录验证"),
            Event::LoginError(_) => connection(session, "登录失败，请检查服务端"),
            Event::SetAllChatGroups(_) => match Vec::<ChatGroup>::deserialize(data) {
                Ok(list) => groups.apply_server(account, list),
                Err(_) => notice("分组列表格式无效，已保留现有分组"),
            },
            Event::SetAllRooms(_) | Event::UpdateRoom(_) => {
                let full = matches!(event.kind, Event::SetAllRooms(_));
                let Some(mut list) = room_updates(data, full) else {
                    notice("会话列表格式无效");
                    return;
                };
                if full {
                    let keep: HashSet<_> = list.iter().map(|(r, _)| r.room_id).collect();
                    session.rooms.retain(|id, _| keep.contains(id));
                    let locals: HashSet<_> = session.rooms.values().map(|c| c.local_id).collect();
                    let before = rooms.len();
                    rooms.retain(|r| r.account != account || locals.contains(&r.id));
                    self.media_changed |= rooms.len() != before;
                    list.sort_by_key(|(r, _)| std::cmp::Reverse((r.index, r.utime)));
                }
                let mut indices: HashMap<_, _> =
                    rooms.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
                for (wire, raw) in list {
                    let state = session.rooms.entry(wire.room_id).or_insert_with(|| {
                        self.next_room += 1;
                        Conversation {
                            local_id: self.next_room,
                            ..Default::default()
                        }
                    });
                    let i = *indices.entry(state.local_id).or_insert_with(|| {
                        rooms.push(Room {
                            id: state.local_id,
                            remote_id: wire.room_id,
                            account,
                            has_older: true,
                            ..Default::default()
                        });
                        rooms.len() - 1
                    });
                    let room = &mut rooms[i];
                    room.avatar = wire.room_name.chars().take(1).collect();
                    room.name = if multiple {
                        format!("[{account}] {}", wire.room_name)
                    } else {
                        wire.room_name
                    };
                    room.group = wire.room_id < 0;
                    room.color = if room.group { 0x4760D9 } else { 0x368677 };
                    // 摘要只放在 snapshot 里给会话列表用；副标题留占位，撤回时不会残留原文。
                    if room.messages.is_empty() {
                        room.subtitle = if room.group { "群聊" } else { "好友" }.into();
                    }
                    room.pinned = wire.index > 0;
                    room.priority = wire.priority;
                    room.muted = wire.priority < 3;
                    if let Some(mode) = raw.get("notifyMode").and_then(Value::as_u64) {
                        room.notify_mode = mode as u8;
                    }
                    if let Some(ad) = raw.get("autoDownload").and_then(Value::as_bool) {
                        room.auto_download = Some(ad);
                    }
                    if let Some(dp) = raw.get("downloadPath").and_then(Value::as_str) {
                        room.download_path = Some(dp.to_owned());
                    }
                    if wire.utime >= room.activity_ms {
                        // 列表摘要只在会话还没有已校验消息时补位：已有历史或推送一律以 messages 为准，
                        // 摘要被撤回/隐藏作废后，同一活跃时间的重放也不能把原文写回来。
                        if room.messages.is_empty() && wire.utime > room.snapshot_floor_ms {
                            room.snapshot =
                                messages::summary(&wire.last_message, wire.utime, session.user);
                        }
                        room.counted_through_ms = wire.utime;
                        room.activity_ms = wire.utime;
                        room.at_me = matches!(wire.at, At::Bool(true));
                        room.at_all = matches!(wire.at, At::All);
                        let unread = if wire.utime > 0 && wire.utime <= room.read_through_ms {
                            0
                        } else {
                            wire.unread_count as usize
                        };
                        room.unread = unread.max(usize::from(room.manual_unread));
                    }
                }
                refresh = true;
            }
            Event::SetMessages(_) | Event::AppendOlderMessages(_) => {
                let Some(remote) = data["roomId"].as_i64() else {
                    return;
                };
                let Some((state, room)) = session.find(data, rooms) else {
                    return;
                };
                if matches!(event.kind, Event::AppendOlderMessages(_)) && state.request.is_none() {
                    return;
                }
                if matches!(event.kind, Event::AppendOlderMessages(_)) {
                    state.request = None;
                }
                room.loading = state.request.is_some();
                let Ok(page) = Vec::<WireMessage>::deserialize(&data["messages"]) else {
                    notice("历史消息格式无效，请重新加载");
                    return;
                };
                state.snapshot = true;
                let before = room.messages.len();
                // 同一页中的引用也要服从该页后面才出现的撤回标记。
                let mut changed = false;
                for msg in &page {
                    changed |= session.redactions.record(remote, msg);
                }
                if changed {
                    self.media_changed |= session.redactions.apply(remote, room);
                }
                messages::merge(
                    room,
                    page,
                    session.user,
                    &mut self.next_message,
                    remote,
                    &session.redactions,
                );
                if let Some(raw_list) = data["messages"].as_array() {
                    messages::apply_extras(room, raw_list);
                }
                room.has_older = if matches!(event.kind, Event::SetMessages(_)) {
                    !room.messages.is_empty()
                } else {
                    room.messages.len() > before
                };
            }
            Event::AddMessage(_) => {
                let Ok(new) = NewMessage::deserialize(data) else {
                    notice("新消息格式无效");
                    return;
                };
                let mine = session.user;
                // 服务端可在房间列表之前推送首条消息，先创建同账号的临时会话。
                // 后续列表只补元数据，不能换掉本地身份、首条消息或草稿。
                if new.room_id == 0 {
                    return;
                }
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    session.rooms.entry(new.room_id)
                {
                    self.next_room += 1;
                    let id = self.next_room;
                    entry.insert(Conversation {
                        local_id: id,
                        ..Default::default()
                    });
                    let group = new.room_id < 0;
                    let name = if group || mine == Some(new.msg.sender_id) {
                        "新会话".into()
                    } else {
                        new.msg.sender_name.clone()
                    };
                    rooms.push(Room {
                        id,
                        account,
                        remote_id: new.room_id,
                        avatar: name.chars().take(1).collect(),
                        name,
                        group,
                        priority: 3,
                        color: 0x4760D9,
                        has_older: true,
                        ..Default::default()
                    });
                    refresh = true;
                }
                let Some((state, room)) = session.find(data, rooms) else {
                    return;
                };
                let own_media = mine == Some(new.msg.sender_id) && !new.msg.files.is_empty();
                if mine == Some(new.msg.sender_id) {
                    state.pending.echo(room, &new.msg);
                }
                let remote = new.room_id;
                if session.redactions.record(remote, &new.msg) {
                    self.media_changed |= session.redactions.apply(remote, room);
                }
                let before = room.messages.len();
                self.media_changed |= messages::push(
                    room,
                    new.msg,
                    mine,
                    &mut self.next_message,
                    remote,
                    &session.redactions,
                );
                if own_media && let Some(state) = session.rooms.get_mut(&remote) {
                    state.pending.verify(room);
                }
                if let Some(raw_msg) = data.get("message") {
                    messages::apply_extras(room, std::slice::from_ref(raw_msg));
                }
                if room.messages.len() > before
                    && room.messages.last().is_some_and(|m| !m.mine && !m.system)
                {
                    self.updates.push(Update::Incoming(account, room.id));
                }
            }
            Event::DeleteMessage(_) | Event::HideMessage(_) => {
                let Some(id) = data.as_str().or_else(|| data.get("messageId")?.as_str()) else {
                    return;
                };
                let scope = data.get("roomId").and_then(Value::as_i64);
                if data.is_object() && scope.is_none() {
                    return;
                }
                let reason = if matches!(event.kind, Event::DeleteMessage(_)) {
                    "消息已撤回"
                } else {
                    "消息已隐藏"
                };
                session.redactions.remember(scope, id, reason);
                let snapshot_room = scope.or_else(|| messages::legacy_room(id)).or_else(|| {
                    rooms
                        .iter()
                        .find(|r| {
                            r.account == account && r.messages.iter().any(|m| m.remote_id == id)
                        })
                        .map(|r| r.remote_id)
                });
                for room in rooms.iter_mut().filter(|r| {
                    r.account == account && scope.is_none_or(|target| r.remote_id == target)
                }) {
                    // 字符串撤回没有房间号。不能定位时保守清除该账号未核实的摘要，
                    // 同一活跃时间的列表重放也不能恢复已撤回的原文。
                    if snapshot_room.is_none_or(|remote| remote == room.remote_id)
                        && (room.snapshot.is_some()
                            || (scope.is_some() && room.messages.is_empty()))
                    {
                        room.snapshot = None;
                        room.snapshot_floor_ms = room.snapshot_floor_ms.max(room.activity_ms);
                        room.subtitle = if room.group { "群聊" } else { "好友" }.into();
                    }
                    self.media_changed |= session.redactions.apply(room.remote_id, room);
                }
            }
            Event::RenewMessage(_) => {
                let (Some(remote), Some(id), Some(update)) = (
                    data["roomId"].as_i64(),
                    data["messageId"].as_str(),
                    data.get("message"),
                ) else {
                    return;
                };
                let Some((_, room)) = session.find(data, rooms) else {
                    return;
                };
                let reason = if update["deleted"] == true {
                    Some("消息已撤回")
                } else if update["flash"] == true {
                    Some("闪照不支持查看")
                } else if update["hide"] == true && update["reveal"] != true {
                    Some("消息已隐藏")
                } else {
                    None
                };
                if let Some(reason) = reason {
                    session.redactions.remember(Some(remote), id, reason);
                    self.media_changed |= session.redactions.apply(remote, room);
                } else if let Some(index) = room
                    .messages
                    .iter()
                    .position(|m| !m.system && m.remote_id == id)
                {
                    if let Some(content) = update["content"].as_str() {
                        room.messages[index].text = content.into();
                        room.messages[index].forward = None;
                    }
                    if let Some(md) = update.get("markdown").and_then(Value::as_bool) {
                        room.messages[index].markdown = md;
                    }
                    if update.get("button_rows").is_some() {
                        room.messages[index].button_rows =
                            messages::parse_button_rows(update.get("button_rows"));
                    }
                    if update.get("emoji_reactions").is_some() {
                        room.messages[index].reactions =
                            messages::parse_reactions(update.get("emoji_reactions"));
                    }
                    messages::revised(room, index);
                }
            }
            Event::SyncRead(_) => {
                if let Some(c) = data.as_i64().and_then(|id| session.rooms.get(&id))
                    && let Some(room) = rooms.iter_mut().find(|r| r.id == c.local_id)
                {
                    room.read_through_ms = room.read_through_ms.max(room.activity_ms);
                    room.unread = usize::from(room.manual_unread);
                }
            }
            Event::CommandFailed(_) => {
                let Some((state, room)) = session.find(data, rooms) else {
                    if route {
                        self.updates.push(Update::Event(account, event));
                    }
                    return;
                };
                match data["kind"].as_str() {
                    Some("olderTimeout") if state.request != data["request"].as_u64() => {}
                    Some("fetchMessages" | "olderTimeout") => {
                        state.request = None;
                        room.loading = false;
                        notice("加载失败，请重试");
                    }
                    Some("sendMessage" | "sendImageMessage" | "sendMultiImageMessage") => {
                        notice(state.pending.failed(room));
                    }
                    _ => {}
                }
            }
            Event::MessageError(_) | Event::NotifyError(_) => notice("服务端报告错误，请核实记录"),
            _ => {}
        }
        let disconnected = ready && !(session.ready && session.identity_confirmed);
        if !ready && session.ready && session.identity_confirmed {
            self.refresh_windows = true;
            refresh = true;
            if let (Some(endpoint), Some(identity)) = (session.group_endpoint.take(), session.user)
                && let Err(error) =
                    groups.load_local(account, &super::config::group_key(&endpoint, identity))
            {
                notice(&error);
            }
            for queued in std::mem::take(&mut session.waiting) {
                self.apply(queued, rooms, selected, status, groups);
            }
        }
        if disconnected {
            self.loader.cancel(account, rooms);
            self.avatars.cancel(account);
            self.reset_features(account, false);
            self.media_changed = true;
        }
        if refresh {
            if rooms.len() > 1 {
                rooms.retain(|r| r.account != 0);
            }
            if rooms.is_empty() {
                rooms.push(Room::default());
            }
            *selected = rooms
                .iter()
                .position(|r| Some(r.id) == selected_id)
                .or_else(|| {
                    rooms
                        .iter()
                        .position(|r| Some(r.account) == selected_account && !r.hidden)
                })
                .or_else(|| {
                    rooms
                        .iter()
                        .position(|r| Some(r.account) == selected_account)
                })
                .unwrap_or(0);
            if selected_account.is_some_and(|a| a != 0 && a != rooms[*selected].account) {
                *status = "原会话已不在列表，已切换账号，请确认发送目标".into();
            }
            let current = &mut rooms[*selected];
            if selected_account.is_none_or(|a| a == 0) && current.account != 0 {
                status.clear();
            }
            if self
                .sessions
                .get(&current.account)
                .is_some_and(|s| s.ready && s.identity_confirmed)
                && let Err(error) = self.fetch(current, false)
            {
                *status = format!("账号 {} · {error}", current.account);
            }
        }
        if route {
            self.updates.push(Update::Event(account, event));
        }
    }
}

impl Session {
    fn find<'a, 'b>(
        &'a mut self,
        data: &Value,
        rooms: &'b mut [Room],
    ) -> Option<(&'a mut Conversation, &'b mut Room)> {
        let state = self.rooms.get_mut(&data["roomId"].as_i64()?)?;
        let room = rooms.iter_mut().find(|r| r.id == state.local_id)?;
        Some((state, room))
    }

    fn disconnect(&mut self, account: usize, rooms: &mut [Room]) {
        self.ready = false;
        self.identity_confirmed = false;
        self.waiting.clear();
        for state in self.rooms.values_mut() {
            state.snapshot = false;
            state.request = None;
            state.pending.disconnect();
        }
        for room in rooms.iter_mut().filter(|r| r.account == account) {
            room.loading = false;
        }
    }
}
