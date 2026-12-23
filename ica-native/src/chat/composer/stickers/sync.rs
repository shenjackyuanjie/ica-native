//! 当前 Bridge 表情库的自动/手动同步。只消费匹配连接、请求号和协议阶段的回执。

pub mod transfer;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};

use crate::ica::{BridgeEvent, IcaCommand};
use crate::model::Chat;

use super::{Scope, StickerHub, market, next_request_id};
use transfer::{Completed, Plan};

const TOKEN: &str = "stickerSync:requestToken";
const MANIFEST: &str = "stickerSync:manifest";
const MKDIR: &str = "stickerSync:mkdir";

#[derive(Default)]
pub struct Sync {
    automatic: bool,
    dirty: bool,
    revision: Option<u64>,
    flight: Option<Flight>,
}

struct Flight {
    manual: bool,
    alive: Arc<AtomicBool>,
    phase: Phase,
}

enum Phase {
    Token(u64),
    Manifest(u64, String),
    Dirs(u64, String, Plan),
    Transfer(Receiver<Result<Completed, &'static str>>),
}

impl Drop for Flight {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
    }
}

impl Sync {
    pub fn changed(&mut self) {
        self.dirty = true;
    }

    pub fn automatic(&mut self, enabled: bool) {
        if self.automatic == enabled {
            return;
        }
        self.automatic = enabled;
        if enabled {
            self.changed();
        } else if let Some(flight) = &self.flight
            && !flight.manual
        {
            // 保留本次占位直到回执或 worker 收尾；快速重新开启也不会发出重复请求。
            flight.alive.store(false, Ordering::Release);
        }
    }

    pub fn busy(&self) -> bool {
        self.flight.is_some()
    }

    fn cancel(&mut self) {
        if let Some(flight) = &self.flight {
            flight.alive.store(false, Ordering::Release);
        }
    }

    pub fn begin(&mut self, supported: bool, manual: bool) -> Option<IcaCommand> {
        if !supported || self.busy() || !manual && !(self.automatic && self.dirty) {
            return None;
        }
        self.dirty = false;
        let id = next_request_id();
        self.flight = Some(Flight {
            manual,
            alive: Arc::new(AtomicBool::new(true)),
            phase: Phase::Token(id),
        });
        Some(command(TOKEN, id, vec![]))
    }

    fn remote_changed(&mut self, data: &Value) {
        if let Some(revision) = data["revision"].as_u64()
            && self.revision != Some(revision)
        {
            self.revision = Some(revision);
            self.changed();
        }
    }
}

fn command(event: &str, id: u64, args: Vec<Value>) -> IcaCommand {
    IcaCommand::SocketApiCallTracked {
        event: event.into(),
        args,
        expect_ack: true,
        request_id: id,
    }
}

impl StickerHub {
    pub fn sync_busy(&self) -> bool {
        self.sync.busy()
    }

    pub fn manual_sync(&mut self, supported: bool) -> Option<IcaCommand> {
        self.sync.begin(supported, true)
    }

    fn sync_reply(
        &mut self,
        base: &str,
        event: &str,
        id: u64,
        reply: Result<&Value, ()>,
        waker: Option<cpui::Waker>,
    ) -> Option<IcaCommand> {
        if self
            .sync
            .flight
            .as_ref()
            .is_none_or(|flight| match &flight.phase {
                Phase::Token(wait) => event != TOKEN || id != *wait,
                Phase::Manifest(wait, _) => event != MANIFEST || id != *wait,
                Phase::Dirs(wait, ..) => event != MKDIR || id != *wait,
                Phase::Transfer(_) => true,
            })
        {
            return None;
        }
        let mut flight = self.sync.flight.take()?;
        if !flight.alive.load(Ordering::Acquire) {
            return None;
        }
        let result: Result<Option<IcaCommand>, &str> = (|| {
            let ack = reply
                .ok()
                .and_then(|ack| ack.get(0))
                .filter(|data| data["ok"] == true)
                .ok_or("Bridge 未确认贴图同步请求")?;
            // 先换出阶段，敏感凭证仅留在本次同步。
            match std::mem::replace(&mut flight.phase, Phase::Token(0)) {
                Phase::Token(_) => {
                    let token = ack["token"]
                        .as_str()
                        .filter(|value| !value.is_empty() && value.len() <= 512)
                        .ok_or("Bridge 未返回同步凭证")?;
                    let id = next_request_id();
                    flight.phase = Phase::Manifest(id, token.into());
                    Ok(Some(command(MANIFEST, id, vec![])))
                }
                Phase::Manifest(_, token) => {
                    self.ensure_loaded();
                    let plan = Plan::new(self, ack)?;
                    if self.sync.revision.is_none() {
                        self.sync.revision = ack["revision"].as_u64();
                    }
                    if plan.has_remote_dirs() {
                        let id = next_request_id();
                        let command = command(MKDIR, id, vec![json!({"dirs": plan.remote_dirs()})]);
                        flight.phase = Phase::Dirs(id, token, plan);
                        Ok(Some(command))
                    } else {
                        flight.phase = Phase::Transfer(transfer::start(
                            base,
                            token,
                            plan,
                            flight.alive.clone(),
                            waker,
                        )?);
                        Ok(None)
                    }
                }
                Phase::Dirs(_, token, plan) => {
                    flight.phase = Phase::Transfer(transfer::start(
                        base,
                        token,
                        plan,
                        flight.alive.clone(),
                        waker,
                    )?);
                    Ok(None)
                }
                Phase::Transfer(_) => unreachable!(),
            }
        })();
        match result {
            Ok(command) => {
                self.sync.flight = Some(flight);
                command
            }
            Err(e) => {
                self.notice = Some(format!("贴图同步失败：{e}"));
                None
            }
        }
    }

    fn poll_sync(&mut self) {
        let Some(flight) = &self.sync.flight else {
            return;
        };
        let Phase::Transfer(rx) = &flight.phase else {
            return;
        };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("贴图传输中断"),
            Ok(result) => result,
        };
        if flight.alive.load(Ordering::Acquire) {
            self.notice = Some(match result.and_then(Completed::apply) {
                Ok((downloaded, uploaded)) => {
                    format!("双向同步完成：下载 {downloaded} 张，上传 {uploaded} 张")
                }
                Err(e) => format!("贴图未完全同步：{e}"),
            });
            self.reload();
        }
        self.sync.flight = None;
    }
}

/// 每轮在原始事件前更新账号、连接代际与已保存开关；旧请求既不推进也不写入当前库。
pub fn tick(chat: &mut Chat) {
    let enabled = chat.preferences.committed_reading().auto_sticker_sync;
    let current = chat
        .main_room_index()
        .and_then(|index| Scope::current(chat, chat.rooms[index].account));
    let expired: Vec<_> = chat
        .favorites
        .stickers
        .scopes
        .keys()
        .filter(|scope| Scope::current(chat, scope.account).as_ref() != Some(*scope))
        .cloned()
        .collect();
    let public = &mut chat.favorites.stickers;
    for scope in expired {
        public.scopes.remove(&scope);
    }
    public.poll_market();
    if public.active_scope != current {
        if let Some(old) = &public.active_scope
            && let Some(hub) = public.scopes.get_mut(old)
        {
            hub.sync.cancel();
        }
        public.active_scope = current.clone();
    }
    if enabled
        && let Some(scope) = &current
        && scope.supported
    {
        public.scoped_hub(scope);
    }
    let mut requests = Vec::new();
    for (scope, hub) in &mut public.scopes {
        hub.sync
            .automatic(enabled && current.as_ref() == Some(scope) && scope.supported);
        hub.poll_market();
        hub.poll_sync();
        if let Some(command) = hub.sync.begin(scope.supported, false) {
            requests.push((scope.clone(), command));
        }
    }
    for (scope, command) in requests {
        send(chat, &scope, command);
    }
}

pub fn command_failed(chat: &mut Chat, scope: &Scope, event: &str, id: u64) {
    if let Some(hub) = chat.favorites.stickers.scopes.get_mut(scope) {
        if event == market::SEARCH_EVENT {
            hub.market.reply(id, Err(()));
        } else {
            hub.sync_reply("", event, id, Err(()), None);
        }
    }
}

fn send(chat: &mut Chat, scope: &Scope, command: IcaCommand) {
    let IcaCommand::SocketApiCallTracked {
        event, request_id, ..
    } = &command
    else {
        return;
    };
    let (event, id) = (event.clone(), *request_id);
    if chat.dispatch_account(scope.account, command).is_err() {
        command_failed(chat, scope, &event, id);
    }
}

pub fn on_event(chat: &mut Chat, account: usize, uin: i64, event: &BridgeEvent) {
    let Some(bridge) = &chat.bridge else { return };
    if bridge.account_uid(account) != Some(uin) {
        return;
    }
    let payload = event.payload();
    let data = payload.get(0).unwrap_or(payload);
    if event.name() == "stickerSyncUpdated" {
        if let Some(scope) = Scope::current(chat, account)
            && let Some(hub) = chat.favorites.stickers.scopes.get_mut(&scope)
        {
            hub.sync.remote_changed(data);
            if let Some(waker) = &chat.favorites.stickers.waker {
                waker.wake();
            }
        }
        return;
    }
    let api = data["event"].as_str().unwrap_or_default();
    let result = match event.name() {
        "commandFailed" if data["kind"] == "socketApiCall" => Err(()),
        "socketApiResponse" => Ok(&data["ack"]),
        _ => return,
    };
    if api == "getRoamingStamp" {
        let roaming = &mut chat.favorites.stickers.roaming;
        match result {
            Ok(ack) => roaming.list_received(account, ack),
            Err(()) => roaming.list_failed(account),
        }
        return;
    }
    let Some(id) = data["requestId"].as_u64() else {
        return;
    };
    let Some(scope) = Scope::current(chat, account) else {
        return;
    };
    let base = bridge.http_url(account).unwrap_or_default().to_owned();
    let waker = chat.favorites.stickers.waker.clone();
    let Some(hub) = chat.favorites.stickers.scopes.get_mut(&scope) else {
        return;
    };
    if api == market::SEARCH_EVENT {
        hub.market.reply(id, result);
    } else if let Some(next) = hub.sync_reply(&base, api, id, result, waker) {
        send(chat, &scope, next);
    }
    if matches!(api, TOKEN | MANIFEST | MKDIR)
        && let Some(waker) = &chat.favorites.stickers.waker
    {
        waker.wake();
    }
}
