//! 两种数据来源共享的会话状态；演示数据从不写进连接模式。

use crate::{bridge::Bridge, composer, demo, history::History, shell::Shell};
use chrono::Local;
use std::sync::Arc;

pub const MAX_IMAGES: usize = 9;
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;

/// 内嵌或本地图片共享编码数据。远程图只有用户明确请求后才会填充 bytes。
#[derive(Clone, Default)]
pub struct Picture {
    pub bytes: Option<Arc<[u8]>>,
    pub remote: Option<crate::media::Remote>,
    pub loading: bool,
    pub error: Option<&'static str>,
}

impl Picture {
    pub fn local(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self {
            bytes: Some(bytes.into()),
            ..Default::default()
        }
    }
}

#[derive(Clone, Default)]
pub struct Message {
    pub id: u64,
    pub remote_id: String,
    pub timestamp_ms: i64,
    pub author: String,
    /// 自己的气泡显示“我”；协议引用仍使用原始发言人名。
    pub reply_author: Option<String>,
    pub avatar: String,
    pub color: u32,
    pub time: String,
    pub text: String,
    pub mine: bool,
    pub images: Vec<Picture>,
    /// 只保留协议引用所需的文件描述，不回传原始图片地址或内嵌数据。
    pub reply_files: Vec<crate::ica::types::files::MessageFile>,
    pub file: Option<String>,
    pub quote: Option<String>,
    pub quote_id: Option<String>,
    pub system: bool,
}

impl Message {
    /// 编辑器只需引用身份和摘要，不能让草稿长期持有下载缓存。
    pub fn as_reference(&self) -> Self {
        Self {
            id: self.id,
            remote_id: self.remote_id.clone(),
            author: self.author.clone(),
            text: self.text.clone(),
            images: vec![Picture::default(); self.images.len()],
            file: self.file.clone(),
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub struct Room {
    /// 界面键在所有账号间唯一，不直接拿协议房间号做缓存键。
    pub id: i64,
    /// 原协议房间号仅与 account 组合使用；不能代替窗口和列表绑定的 id。
    pub remote_id: i64,
    pub account: usize,
    pub name: String,
    pub subtitle: String,
    pub avatar: String,
    pub color: u32,
    pub unread: usize,
    pub pinned: bool,
    pub muted: bool,
    pub priority: u8,
    pub at_me: bool,
    pub at_all: bool,
    pub group: bool,
    pub messages: Vec<Message>,
    pub draft: composer::Draft,
    pub reply: Option<Message>,
    pub has_older: bool,
    pub loading: bool,
    pub lookup: crate::lookup::Lookup,
    pub selection: crate::message_ops::Selection,
}

pub struct Chat {
    pub rooms: Vec<Room>,
    pub selected: usize,
    pub dark: bool,
    pub status: String,
    pub send_key: composer::SendKey,
    pub focus_composer: bool,
    pub auto_push: bool,
    pub history: History,
    pub shell: Shell,
    pub viewer: crate::viewer::Viewer,
    pub windows: crate::windows::Windows,
    pub preferences: crate::preferences::Preferences,
    pub groups: crate::groups::Groups,
    pub group_editor: crate::group_editor::GroupEditor,
    pub bridge: Option<Bridge>,
}

impl Default for Chat {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Chat {
    pub fn new(bridge: Option<Bridge>) -> Self {
        let mut chat = Self::connecting();
        if let Some(connection) = bridge {
            chat.rooms.push(Room::default());
            let options = &connection.group_options;
            chat.groups.disable_chat_group = options.disable_chat_group;
            chat.groups.disable_chat_group_dot = options.disable_chat_group_dot;
            chat.groups.hide_chat_group_sidebar = options.hide_chat_group_sidebar;
            chat.bridge = Some(connection);
        } else {
            chat.rooms = demo::rooms();
            chat.groups = crate::groups::Groups::demo(&chat.rooms);
            chat.status = "离线演示".into();
        }
        chat
    }

    pub fn connecting() -> Self {
        Self {
            rooms: Vec::new(),
            selected: 0,
            dark: false,
            status: "正在连接…".into(),
            send_key: Default::default(),
            focus_composer: false,
            auto_push: false,
            history: Default::default(),
            shell: Default::default(),
            viewer: Default::default(),
            windows: Default::default(),
            preferences: Default::default(),
            groups: Default::default(),
            group_editor: Default::default(),
            bridge: None,
        }
    }

    pub fn room(&self) -> &Room {
        &self.rooms[self.selected]
    }

    pub fn room_mut(&mut self) -> &mut Room {
        &mut self.rooms[self.selected]
    }

    pub fn select(&mut self, index: usize) {
        self.selected = index;
        self.focus_composer = true;
        self.fetch(index, false);
    }

    pub fn fetch(&mut self, index: usize, older: bool) {
        if let Some(bridge) = &mut self.bridge
            && let Err(error) = bridge.fetch(&mut self.rooms[index], older)
        {
            self.status = error.into();
        }
    }

    #[cfg(test)]
    pub fn load_older(&mut self) {
        self.load_older_at(self.selected);
    }

    pub fn load_older_at(&mut self, index: usize) {
        let Some(room) = self.rooms.get_mut(index) else {
            return;
        };
        if room.loading || !room.has_older {
            return;
        }
        if self.bridge.is_some() {
            self.fetch(index, true);
        } else {
            demo::load_older(room);
        }
    }

    pub fn load_picture(&mut self, room_index: usize, message_id: u64, index: usize) {
        if let Some(bridge) = &mut self.bridge
            && let Some(room) = self.rooms.get_mut(room_index)
            && let Err(error) = bridge.load_picture(room, message_id, index)
        {
            self.status = error.into();
        }
    }

    pub fn simulate(&mut self) {
        if self.bridge.is_none() {
            let room = self.room_mut();
            room.messages.push(demo::incoming(room));
            room.unread += 1;
        }
    }

    #[cfg(test)]
    pub fn send(&mut self, message: Message) -> bool {
        self.send_at(self.selected, message)
    }

    /// 返回成功表示可以清空编辑器；连接模式的送达回显仍由服务端驱动。
    pub fn send_at(&mut self, index: usize, mut message: Message) -> bool {
        let Some(room) = self.rooms.get_mut(index) else {
            return false;
        };
        if let Some(bridge) = &mut self.bridge {
            if let Err(error) = bridge.send(room, &message) {
                self.status = error.into();
                return false;
            }
        } else {
            let now = Local::now();
            message.id = room.messages.last().map_or(1, |last| last.id + 1);
            message.timestamp_ms = now.timestamp_millis();
            message.time = now.format("%H:%M").to_string();
            message.mine = true;
            message.color = 0x4760D9;
            message.author = "我".into();
            message.avatar = "我".into();
            message.quote = room.reply.as_ref().map(|reply| {
                let body = if !reply.text.is_empty() {
                    &reply.text
                } else {
                    reply.file.as_deref().unwrap_or("[图片]")
                };
                format!(
                    "{}：{}",
                    reply.author,
                    body.chars().take(80).collect::<String>()
                )
            });
            room.messages.push(message);
        }
        room.reply = None;
        self.history.jump_to_end(room.id);
        true
    }
}
