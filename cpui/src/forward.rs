//! 每个聊天窗口独立浏览合并转发；只接受本账号、原消息代际和当前层请求的响应。

mod card;
mod details;
#[cfg(test)]
#[path = "forward/tests/forward.rs"]
mod tests;
mod view;

use std::{collections::HashMap, sync::Arc, time::Instant};

use cpui::Window;
use serde_json::Value;

use crate::{
    history::Images,
    ica::{BridgeEvent, BridgeEventKind as Event, IcaCommand},
    media::Loader,
    model::{Chat, Room},
    windows,
};
pub use card::{Card, demo, parse, summary};
pub use view::show;

#[derive(Default)]
pub struct Forward {
    serial: u64,
    views: HashMap<Window, View>,
    prompts: HashMap<Window, Prompt>,
}

impl Forward {
    pub fn retain(&mut self, open: &[Window]) {
        self.views.retain(|window, _| open.contains(window));
        self.prompts.retain(|window, _| open.contains(window));
    }

    pub fn disconnect(&mut self, account: usize) {
        self.views
            .retain(|_, view| view.page.room.account != account);
        self.prompts.retain(|_, prompt| prompt.account != account);
    }
}

struct Prompt {
    opening: bool,
    account: usize,
    res_id: String,
    file_name: String,
    error: Option<&'static str>,
}

enum Source {
    Message { id: u64, root: Card },
    Manual,
}

struct View {
    opening: bool,
    source: Source,
    parents: Vec<Page>,
    page: Page,
    loader: Loader,
    images: Images,
}

struct Page {
    token: u64,
    card: Card,
    state: State,
    // 仅为复用图片加载器保留来源会话键。详情消息从不写入历史或参与发送。
    room: Room,
    anchor: Option<(usize, f32)>,
    highlight: Option<usize>,
}

enum State {
    Loading(Instant),
    Ready,
    Error(&'static str),
}

fn original(room: &Room, id: u64) -> Option<&Card> {
    room.messages
        .iter()
        .find(|m| m.id == id && !m.system && !m.hidden)?
        .forward
        .as_ref()
}

impl View {
    fn source(&self, chat: &Chat, window: Window) -> Option<usize> {
        let index = windows::index(chat, window)?;
        let current = chat.rooms.get(index)?;
        let expected = &self.page.room;
        if current.account != expected.account
            || current.id != expected.id
            || current.remote_id != expected.remote_id
        {
            return None;
        }
        match &self.source {
            Source::Message { id, root } => {
                Arc::ptr_eq(&root.0, &original(current, *id)?.0).then_some(index)
            }
            Source::Manual => Some(index),
        }
    }
}

pub fn open(chat: &mut Chat, window: Window, index: usize, message: u64) {
    if windows::index(chat, window) != Some(index) {
        return;
    }
    let Some(root) = original(&chat.rooms[index], message).cloned() else {
        return;
    };
    let page = Page::begin(chat, index, root.clone(), false);
    chat.forward.views.insert(
        window,
        View {
            opening: true,
            source: Source::Message { id: message, root },
            page,
            parents: Vec::new(),
            loader: Loader::default(),
            images: Images::default(),
        },
    );
}

pub fn open_manual(chat: &mut Chat, window: Window) {
    let Some(index) = windows::index(chat, window) else {
        return;
    };
    let account = chat.rooms[index].account;
    chat.forward.prompts.insert(
        window,
        Prompt {
            opening: true,
            account,
            res_id: String::new(),
            file_name: String::new(),
            error: None,
        },
    );
}

pub fn open_by_res_id(
    chat: &mut Chat,
    window: Window,
    index: usize,
    res_id: String,
    file_name: Option<String>,
) -> Result<(), &'static str> {
    if windows::index(chat, window) != Some(index) {
        return Err("会话窗口已失效");
    }
    let res_id = res_id.trim().to_owned();
    if res_id.is_empty() {
        return Err("请输入合并转发资源 ID");
    }
    if res_id.len() > 256 || res_id.chars().any(char::is_control) {
        return Err("合并转发资源 ID 格式无效");
    }
    let file_name = file_name
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if file_name
        .as_deref()
        .is_some_and(|value| value.len() > 256 || value.chars().any(char::is_control))
    {
        return Err("合并转发文件名格式无效");
    }
    let card = Card::manual(res_id, file_name);
    let page = Page::begin(chat, index, card, false);
    chat.forward.views.insert(
        window,
        View {
            opening: true,
            source: Source::Manual,
            page,
            parents: Vec::new(),
            loader: Loader::default(),
            images: Images::default(),
        },
    );
    Ok(())
}

impl Page {
    fn begin(chat: &mut Chat, index: usize, card: Card, retry: bool) -> Self {
        chat.forward.serial += 1;
        let token = chat.forward.serial;
        let room = &chat.rooms[index];
        let mut page = Self {
            token,
            card,
            anchor: None,
            highlight: None,
            state: State::Loading(Instant::now()),
            room: Room {
                account: room.account,
                id: room.id,
                remote_id: room.remote_id,
                ..Default::default()
            },
        };
        let resource = &page.card.0;
        if !retry && let Some(rows) = &resource.inline {
            page.state = details::populate(&mut page.room, rows, &resource.id);
        } else if let Err(error) = chat.dispatch(index, |_| IcaCommand::FetchForwardMessages {
            request_id: token,
            res_id: resource.id.clone(),
            file_name: resource.file.clone(),
            fallback_res_id: resource.fallback.clone(),
        }) {
            page.state = State::Error(error);
        }
        page
    }

    fn receive(&mut self, data: &Value) {
        let resource = &self.card.0;
        // 回退成功后，下一层应以实际返回的资源为父级。
        let id = data["resId"].as_str().unwrap_or(&resource.id);
        let expected_file = if id == resource.id {
            resource.file.as_deref()
        } else if resource.fallback.as_deref() == Some(id) {
            None
        } else {
            return;
        };
        if data.get("fileName").is_some() && data["fileName"].as_str() != expected_file {
            return;
        }
        self.state = match data["messages"].as_array() {
            Some(rows) => details::populate(&mut self.room, rows, id),
            None => State::Error("未收到有效的聊天记录"),
        };
    }
}

pub fn event(chat: &mut Chat, account: usize, event: &BridgeEvent) {
    let failed = match event.kind {
        Event::ForwardMessagesResponse(_) => false,
        Event::ForwardMessagesFailed(_) => true,
        _ => return,
    };
    let data = event.payload();
    let data = data.get(0).unwrap_or(data);
    let Some(token) = data["requestId"].as_u64() else {
        return;
    };
    let Some((&window, view)) = chat.forward.views.iter().find(|(_, view)| {
        let page = &view.page;
        page.room.account == account
            && page.token == token
            && matches!(page.state, State::Loading(_))
    }) else {
        return;
    };
    if view.source(chat, window).is_none() {
        chat.forward.views.remove(&window);
        return;
    }
    let page = &mut chat.forward.views.get_mut(&window).unwrap().page;
    if failed {
        page.state = State::Error("获取失败或已超时，请检查连接后重试");
    } else {
        page.receive(data);
    }
}
