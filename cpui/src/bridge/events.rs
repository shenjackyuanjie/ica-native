//! 所有视图状态只在 UI 线程变更。先按独立连接定位账号，再在账号内定位协议会话。

use super::{Bridge, Conversation, Pending, Session, messages};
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

impl Bridge {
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
        let multiple = self.sessions.len() > 1;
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
                    | Event::UpdateRoom(_)
                    | Event::SetMessages(_)
                    | Event::AppendOlderMessages(_)
                    | Event::AddMessage(_)
                    | Event::DeleteMessage(_)
                    | Event::HideMessage(_)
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
        let selected_id = rooms.get(*selected).map(|r| r.id);
        let payload = event.payload();
        let data = payload.get(0).unwrap_or(payload);
        let mut refresh = false;
        let mut notice = |text: &str| *status = format!("账号 {account} · {text}");
        match &event.kind {
            Event::Message(_) => match data.as_str() {
                Some("authSucceed") => {
                    session.ready = true;
                    refresh = true;
                    notice("认证成功");
                }
                Some("authFailed" | "authRequired") => {
                    session.disconnect(account, rooms);
                    notice("等待认证");
                }
                _ => {}
            },
            Event::AuthSucceed(_) | Event::SetOnline(_) => {
                session.ready = true;
                refresh = true;
                notice("已连接");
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
                        notice("在线");
                    } else {
                        session.disconnect(account, rooms);
                        notice("离线");
                    }
                    refresh = true;
                }
            }
            Event::SocketConnecting(_) | Event::SocketReconnecting(_) | Event::RequireAuth(_) => {
                session.disconnect(account, rooms);
                notice("连接中");
            }
            Event::AuthFailed(_)
            | Event::RequestSetup(_)
            | Event::SetOffline(_)
            | Event::SocketDisconnected(_)
            | Event::SocketConnectFailed(_)
            | Event::SocketReconnectExhausted(_)
            | Event::Fatal(_) => {
                session.disconnect(account, rooms);
                notice("连接不可用，请检查服务及配置");
            }
            Event::SetAllChatGroups(_) => match Vec::<ChatGroup>::deserialize(data) {
                Ok(list) => groups.apply_server(account, list),
                Err(_) => notice("分组列表格式无效，已保留现有分组"),
            },
            Event::SetAllRooms(_) | Event::UpdateRoom(_) => {
                let full = matches!(event.kind, Event::SetAllRooms(_));
                let parsed = if full {
                    Vec::<WireRoom>::deserialize(data)
                } else {
                    WireRoom::deserialize(data).map(|r| vec![r])
                };
                let Ok(mut list) = parsed else {
                    notice("会话列表格式无效");
                    return;
                };
                if full {
                    let keep: HashSet<_> = list.iter().map(|r| r.room_id).collect();
                    session.rooms.retain(|id, _| keep.contains(id));
                    let locals: HashSet<_> = session.rooms.values().map(|c| c.local_id).collect();
                    let before = rooms.len();
                    rooms.retain(|r| r.account != account || locals.contains(&r.id));
                    self.media_changed |= rooms.len() != before;
                    list.sort_by_key(|r| std::cmp::Reverse((r.index, r.utime)));
                }
                let mut indices: HashMap<_, _> =
                    rooms.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
                for wire in list {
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
                    // lastMessage 没有消息 ID，无法判断摘要是否已被撤回。只显示已校验的历史。
                    if room.messages.is_empty() {
                        room.subtitle = if room.group { "群聊" } else { "好友" }.into();
                    }
                    room.pinned = wire.index > 0;
                    room.priority = wire.priority;
                    room.muted = wire.priority < 3;
                    room.at_me = matches!(wire.at, At::Bool(true));
                    room.at_all = matches!(wire.at, At::All);
                    room.unread = wire.unread_count as usize;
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
                room.loading = false;
                state.request = None;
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
                let Some((state, room)) = session.find(data, rooms) else {
                    return;
                };
                if mine == Some(new.msg.sender_id) {
                    state.pending = None;
                }
                let remote = new.room_id;
                if session.redactions.record(remote, &new.msg) {
                    self.media_changed |= session.redactions.apply(remote, room);
                }
                self.media_changed |= messages::push(
                    room,
                    new.msg,
                    mine,
                    &mut self.next_message,
                    remote,
                    &session.redactions,
                );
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
                for room in rooms.iter_mut().filter(|r| {
                    r.account == account && scope.is_none_or(|target| r.remote_id == target)
                }) {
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
                } else if let Some(content) = update["content"].as_str()
                    && let Some(index) = room
                        .messages
                        .iter()
                        .position(|m| !m.system && m.remote_id == id)
                {
                    room.messages[index].text = content.into();
                    messages::revised(room, index);
                }
            }
            Event::SyncRead(_) => {
                if let Some(c) = data.as_i64().and_then(|id| session.rooms.get(&id))
                    && let Some(room) = rooms.iter_mut().find(|r| r.id == c.local_id)
                {
                    room.unread = 0;
                }
            }
            Event::CommandFailed(_) => {
                let Some((state, room)) = session.find(data, rooms) else {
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
                        if let Some(Pending::Single {
                            text,
                            images,
                            reply_id,
                        }) = state.pending.take()
                            && room.reply.is_none()
                            && room.draft.restore(text, images)
                        {
                            // 发送期间原消息可能已修订或撤回，不能恢复过期引用。
                            room.reply = reply_id.and_then(|id| {
                                room.messages
                                    .iter()
                                    .find(|m| m.id == id && !m.system)
                                    .map(|m| m.as_reference())
                            });
                            notice("草稿已恢复，请核实记录后再发送");
                        } else {
                            notice("发送结果不确定，请先核实聊天记录");
                        }
                    }
                    _ => {}
                }
            }
            Event::MessageError(_) | Event::NotifyError(_) => notice("服务端报告错误，请核实记录"),
            _ => {}
        }
        if ready && !(session.ready && session.identity_confirmed) {
            self.loader.cancel(account, rooms);
            self.media_changed = true;
        }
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
                .unwrap_or(0);
            let current = &mut rooms[*selected];
            if self
                .sessions
                .get(&current.account)
                .is_some_and(|s| s.ready && s.identity_confirmed)
                && let Err(error) = self.fetch(current, false)
            {
                *status = format!("账号 {} · {error}", current.account);
            }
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
            state.pending = None;
        }
        for room in rooms.iter_mut().filter(|r| r.account == account) {
            room.loading = false;
        }
    }
}
