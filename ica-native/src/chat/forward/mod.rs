//! 合并转发详情使用独立窗口，绑定最初的会话账号和原消息代际。

mod card;
mod details;
#[cfg(test)]
#[path = "tests/forward.rs"]
mod tests;
mod view;

use std::{collections::HashMap, sync::Arc, time::Instant};

use cpui::{AppControl, Ui, Window};
use serde_json::Value;

use crate::{
    app::windows,
    chat::auto_scroll::AutoScroll,
    ica::{BridgeEvent, BridgeEventKind as Event, IcaCommand},
    media::{Loader, viewer},
    model::{Chat, Room},
};
pub use card::{Card, body_ranges, parse};
pub use view::show;

#[derive(Default)]
pub struct Forward {
    serial: u64,
    views: HashMap<Window, View>,
    prompts: HashMap<Window, Prompt>,
    closing: Vec<Window>,
}

impl Forward {
    pub fn disconnect(&mut self, account: usize) {
        self.views.retain(|window, view| {
            if view.source.account == account {
                self.closing.push(*window);
                return false;
            }
            true
        });
        self.prompts.retain(|window, prompt| {
            if prompt.source.account == account {
                self.closing.push(*window);
                return false;
            }
            true
        });
    }

    pub fn image_room(&self, source: ImageSource) -> Option<&Room> {
        let view = self.views.get(&source.window)?;
        source.matches(view).then_some(&view.page.room)
    }

    pub fn image_room_mut(&mut self, source: ImageSource) -> Option<(&mut Room, &mut Loader)> {
        let view = self.views.get_mut(&source.window)?;
        source
            .matches(view)
            .then_some((&mut view.page.room, &mut view.loader))
    }

    fn poll_images(&mut self, viewer: &mut viewer::Viewer, app: &mut AppControl<'_>) {
        // 看大图时详情窗可能不再重绘，仍需轮询同一页的原图请求。
        for (window, view) in &mut self.views {
            if view.loader.poll(std::slice::from_mut(&mut view.page.room)) {
                let rooms = std::slice::from_ref(&view.page.room);
                viewer.sync(app, |source| match source {
                    viewer::Source::Forward(source)
                        if source.window == *window && source.matches(view) =>
                    {
                        Some(rooms)
                    }
                    _ => None,
                });
            }
        }
        viewer.sync(app, |source| match source {
            viewer::Source::Forward(source) if self.image_room(source).is_none() => Some(&[]),
            _ => None,
        });
    }
}

/// 详情消息编号只在当前页有效，不能当作普通会话或另一份转发里的消息编号。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageSource {
    window: Window,
    token: u64,
}

impl ImageSource {
    fn matches(self, view: &View) -> bool {
        view.page.token == self.token && matches!(view.page.state, State::Ready)
    }
}

pub fn update(chat: &mut Chat, app: &mut AppControl<'_>) {
    let mut forward = std::mem::take(&mut chat.forward);
    let open = app.windows();
    let mut retain = |window: &Window, source: &Source| {
        if !open.contains(window) {
            return false;
        }
        if !open.contains(&source.window) || source.index(chat).is_none() {
            forward.closing.push(*window);
            return false;
        }
        true
    };
    forward
        .views
        .retain(|window, view| retain(window, &view.source));
    forward
        .prompts
        .retain(|window, prompt| retain(window, &prompt.source));
    for window in forward.closing.drain(..) {
        app.close_window(window);
    }
    forward.poll_images(&mut chat.viewer, app);
    chat.forward = forward;
}

struct Prompt {
    source: Source,
    res_id: String,
    file_name: String,
    error: Option<&'static str>,
}

#[derive(Clone)]
struct Source {
    window: Window,
    account: usize,
    room_id: i64,
    remote_id: i64,
    root: Option<(u64, Card)>,
}

impl Source {
    fn new(window: Window, room: &Room, root: Option<(u64, Card)>) -> Self {
        Self {
            window,
            account: room.account,
            room_id: room.id,
            remote_id: room.remote_id,
            root,
        }
    }

    fn index(&self, chat: &Chat) -> Option<usize> {
        // 主窗可继续切换会话；详情始终只解析创建时的稳定会话键。
        if self.window != Window::MAIN && windows::index(chat, self.window).is_none() {
            return None;
        }
        let index = chat.rooms.iter().position(|room| {
            !room.hidden
                && room.account == self.account
                && room.id == self.room_id
                && room.remote_id == self.remote_id
        })?;
        if let Some((id, root)) = &self.root
            && !Arc::ptr_eq(&root.0, &original(&chat.rooms[index], *id)?.0)
        {
            return None;
        }
        Some(index)
    }
}

struct View {
    source: Source,
    parent: Option<Window>,
    depth: usize,
    page: Page,
    loader: Loader,
}

struct Page {
    token: u64,
    card: Card,
    state: State,
    // 仅为复用图片加载器保留来源会话键。详情消息从不写入历史或参与发送。
    room: Room,
    highlight: Option<usize>,
    auto_scroll: AutoScroll,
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

pub fn open(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, message: u64) {
    if windows::index(chat, ui.window()) != Some(index) {
        return;
    }
    let room = &chat.rooms[index];
    let Some(root) = original(room, message).cloned() else {
        return;
    };
    let source = Source::new(ui.window(), room, Some((message, root.clone())));
    open_details(ui, chat, index, source, root, None, 1);
}

fn open_details(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    source: Source,
    card: Card,
    parent: Option<Window>,
    depth: usize,
) {
    let page = Page::begin(chat, index, card, false);
    let window = Window::named(("forward-details", page.token));
    chat.forward.views.insert(
        window,
        View {
            source,
            parent,
            depth,
            page,
            loader: Loader::default(),
        },
    );
    ui.open_window(window, view::options(ui));
}

pub fn open_manual(ui: &mut Ui<'_>, chat: &mut Chat) {
    let origin = ui.window();
    let Some(index) = windows::index(chat, origin) else {
        return;
    };
    let room = &chat.rooms[index];
    let window = Window::named(("forward-open-res-id", origin, room.id));
    chat.forward
        .prompts
        .entry(window)
        .or_insert_with(|| Prompt {
            source: Source::new(origin, room, None),
            res_id: String::new(),
            file_name: String::new(),
            error: None,
        });
    ui.open_window(
        window,
        windows::options("查看合并转发消息")
            .size(420, 230)
            .min_size(320, 210)
            .centered()
            .locale(ui.locale()),
    );
}

fn manual_card(res_id: &str, file_name: &str) -> Result<Card, &'static str> {
    let res_id = res_id.trim();
    if res_id.is_empty() {
        return Err("请输入合并转发资源 ID");
    }
    if res_id.len() > 256 || res_id.chars().any(char::is_control) {
        return Err("合并转发资源 ID 格式无效");
    }
    let file_name = file_name.trim();
    if file_name.len() > 256 || file_name.chars().any(char::is_control) {
        return Err("合并转发文件名格式无效");
    }
    Ok(Card::manual(
        res_id.to_owned(),
        (!file_name.is_empty()).then(|| file_name.to_owned()),
    ))
}

impl Page {
    fn begin(chat: &mut Chat, index: usize, card: Card, retry: bool) -> Self {
        chat.forward.serial += 1;
        let token = chat.forward.serial;
        let room = &chat.rooms[index];
        let mut page = Self {
            token,
            card,
            highlight: None,
            auto_scroll: AutoScroll::default(),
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
            if chat.is_demo() {
                crate::app::demo::install_forward_picture(&mut page.room, &resource.id);
            }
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
    if view.source.index(chat).is_none() {
        return;
    }
    let page = &mut chat.forward.views.get_mut(&window).unwrap().page;
    if failed {
        page.state = State::Error("获取失败或已超时，请检查连接后重试");
    } else {
        page.receive(data);
    }
}
