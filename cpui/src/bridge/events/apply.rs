//! 事件入口：身份确认、原样暂存、事件分发与视图刷新。

use crate::bridge::events::connection::apply_connection;
use crate::bridge::events::messages::{
    apply_command_failed, apply_history, apply_redaction, apply_renewal, apply_reveal,
    apply_sync_read,
};
use crate::bridge::events::rooms::{apply_rooms, ensure_conversation, retain_rooms};
use crate::bridge::events::{EventEffect, account_notice, room_updates, should_route};
use crate::bridge::gateway::{Gateway, InboundMessage, InboundReply};
use crate::bridge::{Bridge, Update, messages};
use crate::chat::groups::Groups;
use crate::chat_groups::ChatGroup;
use crate::ica::{BridgeEvent, BridgeEventKind as Event, types::message::NewMessage};
use crate::model::Room;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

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
        // 账号停止/注销时同步移除网关状态与当前代际句柄，Noticer 立即不可再提交。
        self.gateway.remove_account(account);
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
                    | Event::RemoveMessages(_)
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
        // 网关只消费已经通过身份门禁、实际进入事件应用的事件，暂存重放不会提前改变状态。
        self.gateway.observe(account, &event);
        let gateway = Arc::clone(&self.gateway);
        // renewMessage 是 Partial<Message> 补丁：这里解析一次，界面合并与后续索引/镜像分发复用同一份结果。
        let renewal = (ready && matches!(event.kind, Event::RenewMessage(_)))
            .then(|| crate::bridge::patch::RenewalPatch::from_payload(event.payload()))
            .flatten();
        // 房间和分组在解析时直接登记到当前会话写集，不再复制大快照挤掉原始消息事件。
        let raw = ((ready || matches!(event.kind, Event::OnlineData(_)))
            && !matches!(
                event.kind,
                Event::SetAllRooms(_)
                    | Event::UpdateRoom(_)
                    | Event::SetAllChatGroups(_)
                    | Event::RenewMessage(_)
            ))
        .then(|| event.clone());
        self.apply_event(
            account,
            ready,
            event,
            rooms,
            selected,
            status,
            groups,
            &gateway,
            renewal.as_ref(),
        );
        if let Some(uin) = self.account_uid(account) {
            if let Some(parsed) = renewal {
                self.push_raw_event(
                    account,
                    uin,
                    crate::bridge::Delivery::Renewal(Box::new(crate::bridge::patch::Renewal {
                        account,
                        uin,
                        room_id: parsed.room_id,
                        message_id: parsed.message_id,
                        patch: parsed.patch,
                    })),
                );
            } else if let Some(event) = raw {
                self.push_raw_event(account, uin, crate::bridge::Delivery::Event(event));
            }
        }
    }

    // 事件处理需要同时改动会话快照、选中项、状态行和分组，拆参数只会转移借用冲突。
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
        gateway: &Gateway,
        renewal: Option<&crate::bridge::patch::RenewalPatch>,
    ) {
        let selected_id = rooms.get(*selected).map(|r| r.id);
        // 识别来源后分发异步响应，禁止把上次登录的操作结果交给当前 UI。
        let route = ready && should_route(&event);
        let selected_account = rooms.get(*selected).map(|r| r.account);
        let effect = self.dispatch_event(
            account,
            &event,
            rooms,
            selected_account,
            status,
            groups,
            gateway,
            renewal,
        );
        let mut refresh = match effect {
            EventEffect::Continue => false,
            EventEffect::Refresh => true,
            EventEffect::Ignore => return,
            EventEffect::StopAccount => {
                // 回推不携带登录代际。丢弃该通道并停止它，避免旧 ACK 写入新账号同号房间。
                self.stop_account(account, rooms, selected, groups);
                account_notice(
                    status,
                    account,
                    "登录账号已变更，该连接已停止，请重新启动连接",
                );
                return;
            }
            EventEffect::RouteOnly => {
                if route {
                    self.updates.push(Update::Event(account, event));
                }
                return;
            }
        };
        refresh |= self.sync_readiness(account, ready, rooms, selected, status, groups);
        if refresh {
            self.refresh_selection(rooms, selected, selected_id, selected_account, status);
        }
        if route {
            self.updates.push(Update::Event(account, event));
        }
    }

    // 各分支按需借用账号会话、房间列表和分组；不把互不相关的可变引用捆在一起。
    #[allow(clippy::too_many_arguments)]
    fn dispatch_event(
        &mut self,
        account: usize,
        event: &BridgeEvent,
        rooms: &mut Vec<Room>,
        selected_account: Option<usize>,
        status: &mut String,
        groups: &mut Groups,
        gateway: &Gateway,
        renewal: Option<&crate::bridge::patch::RenewalPatch>,
    ) -> EventEffect {
        let Some(session) = self.sessions.get_mut(&account) else {
            return EventEffect::Ignore;
        };
        let payload = event.payload();
        let data = payload.get(0).unwrap_or(payload);
        let mut notice = |text: &str| account_notice(status, account, text);
        if let Some(effect) = apply_connection(
            session,
            account,
            &event.kind,
            data,
            rooms,
            selected_account,
            &mut notice,
            gateway,
        ) {
            return effect;
        }
        match &event.kind {
            Event::SetAllChatGroups(_) => {
                match Vec::<ChatGroup>::deserialize(data) {
                    Ok(list) => {
                        session.changes.set_groups(&list, data);
                        groups.apply_server(account, list);
                    }
                    Err(_) => notice("分组列表格式无效，已保留现有分组"),
                }
                EventEffect::Continue
            }
            Event::SetAllRooms(_) | Event::UpdateRoom(_) => {
                let full = matches!(event.kind, Event::SetAllRooms(_));
                let Some(mut list) = room_updates(data, full) else {
                    notice("会话列表格式无效");
                    return EventEffect::Ignore;
                };
                if full {
                    self.media_changed |= retain_rooms(session, account, rooms, &mut list);
                }
                let mark_read = full || payload.get(1).and_then(Value::as_bool) != Some(false);
                apply_rooms(
                    session,
                    account,
                    rooms,
                    list,
                    &mut self.next_room,
                    mark_read,
                )
            }
            Event::SetMessages(_) | Event::AppendOlderMessages(_) => apply_history(
                session,
                &event.kind,
                data,
                rooms,
                &mut self.next_message,
                &mut self.media_changed,
                notice,
            ),
            Event::AddMessage(_) => self.apply_incoming(account, data, rooms, notice, gateway),
            Event::DeleteMessage(_) | Event::HideMessage(_) => apply_redaction(
                session,
                account,
                &event.kind,
                data,
                rooms,
                &mut self.media_changed,
            ),
            Event::RevealMessage(_) => {
                apply_reveal(session, account, data, rooms);
                EventEffect::Continue
            }
            Event::RenewMessage(_) => {
                apply_renewal(session, renewal, rooms, &mut self.media_changed)
            }
            Event::SyncRead(_) => apply_sync_read(session, data, rooms),
            Event::CommandFailed(_) => apply_command_failed(session, data, rooms, notice),
            Event::MessageError(_) | Event::NotifyError(_) => {
                notice("服务端报告错误，请核实记录");
                EventEffect::Continue
            }
            _ => EventEffect::Continue,
        }
    }

    fn apply_incoming(
        &mut self,
        account: usize,
        data: &Value,
        rooms: &mut Vec<Room>,
        mut notice: impl FnMut(&str),
        gateway: &Gateway,
    ) -> EventEffect {
        let Some(session) = self.sessions.get_mut(&account) else {
            return EventEffect::Ignore;
        };
        let Ok(new) = NewMessage::deserialize(data) else {
            notice("新消息格式无效");
            return EventEffect::Ignore;
        };
        let mine = session.user;
        // 服务端可在房间列表之前推送首条消息，先创建同账号的临时会话。
        // 后续列表只补元数据，不能换掉本地身份、首条消息或草稿。
        if new.room_id == 0 || session.redactions.removed(new.room_id, &new.msg.msg_id) {
            return EventEffect::Ignore;
        }
        let refresh = ensure_conversation(session, account, &new, rooms, &mut self.next_room);
        let Some((state, room)) = session.find(data, rooms) else {
            return EventEffect::Ignore;
        };
        let own_media = mine == Some(new.msg.sender_id) && !new.msg.files.is_empty();
        if mine == Some(new.msg.sender_id) {
            state.pending.echo(room, &new.msg);
        }
        let remote = new.room_id;
        if session.redactions.record(remote, &new.msg) {
            self.media_changed |= session.redactions.apply(remote, room);
        }
        let reason = session.redactions.reason(remote, &new.msg.msg_id);
        // 先摘出入站旁路需要的字段；回复原文只随消息进入内存旁路，不写日志。
        let inbound = InboundMessage {
            account,
            generation: gateway.generation(account),
            msg_id: new.msg.msg_id.clone(),
            room_id: new.room_id,
            sender_id: new.msg.sender_id,
            sender_name: new.msg.sender_name.clone(),
            content: reason.map_or_else(|| new.msg.content.clone(), |r| r.label().to_owned()),
            reply: new
                .msg
                .reply
                .as_ref()
                .filter(|reply| {
                    reason.is_none() && session.redactions.reason(remote, &reply.msg_id).is_none()
                })
                .map(|reply| InboundReply {
                    msg_id: reply.msg_id.clone(),
                    content: reply.content.clone(),
                    sender_name: reply.sender_name.clone(),
                }),
            recalled: reason == Some(crate::model::Redaction::Recalled),
            hidden: matches!(
                reason,
                Some(crate::model::Redaction::Hidden | crate::model::Redaction::Flash)
            ),
            system: new.msg.system,
        };
        let before = room.messages.len();
        self.media_changed |= messages::push(
            room,
            new.msg,
            mine,
            &mut self.next_message,
            remote,
            &session.redactions,
        );
        if room.messages.len() > before {
            room.suppress_auto_read = false;
        }
        room.mirror.changed();
        if own_media && let Some(state) = session.rooms.get_mut(&remote) {
            state.pending.verify(room);
        }
        if room.messages.len() > before
            && room.messages.last().is_some_and(|m| !m.mine && !m.system)
        {
            self.updates.push(Update::Incoming(account, room.id));
        }
        // 非阻塞旁路：自发回显与对端消息都在实际处理后投递给 Noticer。
        gateway.publish_inbound(inbound);
        if refresh {
            EventEffect::Refresh
        } else {
            EventEffect::Continue
        }
    }

    fn sync_readiness(
        &mut self,
        account: usize,
        ready: bool,
        rooms: &mut Vec<Room>,
        selected: &mut usize,
        status: &mut String,
        groups: &mut Groups,
    ) -> bool {
        let Some(session) = self.sessions.get_mut(&account) else {
            return false;
        };
        let disconnected = ready && !(session.ready && session.identity_confirmed);
        let connected = !ready && session.ready && session.identity_confirmed;
        if connected {
            self.refresh_windows = true;
            if let (Some(endpoint), Some(identity)) = (session.group_endpoint.take(), session.user)
                && let Err(error) = groups.load_local(
                    account,
                    &crate::bridge::config::group_key(&endpoint, identity),
                )
            {
                account_notice(status, account, &error);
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
        connected
    }

    fn refresh_selection(
        &mut self,
        rooms: &mut Vec<Room>,
        selected: &mut usize,
        selected_id: Option<i64>,
        selected_account: Option<usize>,
        status: &mut String,
    ) {
        // 启动默认落在配置顺序中的第一个启用 Bridge（最小编号账号），
        // 而不是先回话的那个连接；用户主动切走后由入口显式结束启动待定状态。
        let preferred_account = self.sessions.keys().copied().min().unwrap_or(0);
        let initial_pending =
            selected_id.is_none() || selected_id == Some(0) || self.startup_selection.is_some();
        if rooms.len() > 1 {
            rooms.retain(|r| r.account != 0);
        }
        if rooms.is_empty() {
            rooms.push(Room::default());
        }
        let startup_choose = initial_pending && preferred_account != 0;
        if startup_choose {
            let preferred_room = rooms
                .iter()
                .position(|r| r.account == preferred_account && !r.hidden)
                .or_else(|| rooms.iter().position(|r| r.account == preferred_account));
            if let Some(index) = preferred_room {
                *selected = index;
                self.startup_selection = None;
            } else if let Some(index) = self
                .startup_selection
                .and_then(|auto_id| rooms.iter().position(|r| r.id == auto_id && !r.hidden))
            {
                // 临时账号的同一自动选中会话保持稳定，不因无关刷新跳到别的房间。
                *selected = index;
            } else if let Some(account) = rooms
                .iter()
                .filter(|r| r.account != 0)
                .map(|r| r.account)
                .min()
            {
                // 首选账号还在连接时先展示最小可用账号，等首选账号房间到达再切回。
                *selected = rooms
                    .iter()
                    .position(|r| r.account == account && !r.hidden)
                    .or_else(|| rooms.iter().position(|r| r.account == account))
                    .unwrap_or(0);
                self.startup_selection = Some(rooms[*selected].id);
            } else {
                *selected = 0;
                self.startup_selection = None;
            }
        } else {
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
        }
        if !startup_choose
            && selected_account.is_some_and(|a| a != 0 && a != rooms[*selected].account)
        {
            *status = "原会话已不在列表，已切换账号，请确认发送目标".into();
        }
        let current = &mut rooms[*selected];
        if selected_account.is_none_or(|a| a == 0) && current.account != 0 {
            status.clear();
        }
        if self.fetch_history_on_open
            && self
                .sessions
                .get(&current.account)
                .is_some_and(|s| s.ready && s.identity_confirmed)
            && let Err(error) = self.fetch(current, false)
        {
            *status = format!("账号 {} · {error}", current.account);
        }
    }
}
