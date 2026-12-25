//! 消息按稳定键虚拟化，CPUI 负责当前列表的变高测量、前插锚定和贴底。

mod actions;
pub mod auto_fetch;
mod body;
mod card;
mod content;
mod media;
mod selection;
#[cfg(test)]
#[path = "tests/history.rs"]
mod tests;

// 会话列表的单行摘要与正文共用同一套 @ 标记解析；发送端复用同一套链接与排版判定。
pub use actions::RecallPermission;
pub use body::launch as launch_browser;
pub use body::{BodyAction, BodyInteraction, show as show_body};
pub use card::image_positions;
pub use content::target as web_link_target;
pub use content::{Part, face_safe_prefix, pangu_skipping, parse_with, readable};
pub use media::{Requests as ImageRequests, auto_ready, can_force_preview, force_button};

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use cpui::{IconName, Response, Ui};

use crate::{
    app::windows,
    media::viewer::Origin,
    model::{Chat, Message, Room},
};

pub const EXTERNAL_DIALOG: &str = "external-image";

#[derive(Clone, Copy)]
struct ExternalConfirm {
    room: i64,
    message: u64,
    slot: usize,
}

#[derive(Default)]
pub struct History {
    positions: HashMap<i64, Position>,
    /// 启动/登录完成后自动补拉历史的进度。
    pub auto: auto_fetch::State,
    external_confirm: Option<ExternalConfirm>,
}

#[derive(Default)]
struct Position {
    // 离开会话后 CPUI 释放列表。只保存脱离底部时的消息键和行内偏移。
    anchor: Option<(u64, f32)>,
    page_starts: HashSet<u64>,
    jump: Option<Jump>,
    highlight: Option<(u64, Duration)>,
    // 进入会话时的未读边界。只用于显示分隔线和用户主动跳转，不参与已读上报。
    unread: Option<UnreadBoundary>,
    opened: bool,
    // 鼠标滚轮的位移可能在输入结束后的缓动帧才到达预取区。
    offset: Option<f32>,
    scroll_up_until: Option<Duration>,
    /// 中键按下后固定的自动滚动基准点；指针离开基准点越远，滚动越快。
    auto_scroll: Option<AutoScroll>,
}

#[derive(Clone, Copy)]
struct AutoScroll {
    center_y: f32,
}

enum Jump {
    End,
    Message(u64),
}

#[derive(Default)]
struct UnreadBoundary {
    count: usize,
    tail_time: i64,
    read_through: i64,
    anchor: Option<u64>,
    checked: Option<(usize, u64, u64)>,
    jumped: bool,
}

impl UnreadBoundary {
    /// 以列表下发的未读数和尾端时间为边界；没有未读时不创建边界。
    fn opening(room: &Room) -> Option<Self> {
        (room.unread > 0 && !room.manual_unread).then(|| Self {
            count: room.unread,
            tail_time: room.activity_ms.max(
                room.messages
                    .last()
                    .map_or(0, |message| message.timestamp_ms),
            ),
            read_through: room.read_through_ms,
            ..Self::default()
        })
    }

    /// 优先使用已读水位，缺失时按未读数和尾端时间从后向前定位。
    ///
    /// 只读取已加载消息；找不到边界时保持未解析，等后续历史页到达后再试。
    fn resolve(
        &mut self,
        messages: &[Message],
        remote_target: Option<&str>,
        pending: bool,
    ) -> Option<u64> {
        if let Some(id) = self.anchor {
            return Some(id);
        }
        if pending {
            return None;
        }
        if let Some(target) = remote_target.filter(|target| !target.is_empty()) {
            self.anchor = messages
                .iter()
                .find(|message| !message.system && !message.hidden && message.remote_id == target)
                .map(|message| message.id);
            return self.anchor;
        }
        // 未读量大于本地历史时不要每帧重扫，等列表翻页或收到消息再定位。
        let span = (messages.len(), messages.first()?.id, messages.last()?.id);
        if self.checked == Some(span) {
            return None;
        }
        self.checked = Some(span);
        if self.read_through > 0
            && let Some(message) = messages.iter().find(|message| {
                !message.system
                    && !message.hidden
                    && !message.mine
                    && message.timestamp_ms > self.read_through
                    && message.timestamp_ms <= self.tail_time
            })
        {
            self.anchor = Some(message.id);
            return self.anchor;
        }
        let mut suffix = messages
            .iter()
            .rev()
            .filter(|message| message.timestamp_ms <= self.tail_time)
            .peekable();
        // 尾端消息必须已加载，否则无法确认未读段确实在本地历史里。
        if suffix
            .peek()
            .is_some_and(|message| message.timestamp_ms == self.tail_time)
            && let Some(message) = suffix
                .filter(|message| !message.system && !message.hidden && !message.mine)
                .nth(self.count - 1)
        {
            self.anchor = Some(message.id);
        }
        self.anchor
    }
}

impl History {
    pub fn confirm_external(&mut self, room: i64, message: u64, slot: usize) {
        self.external_confirm = Some(ExternalConfirm {
            room,
            message,
            slot,
        });
    }

    /// 切换会话时重建未读边界，不修改未读计数。
    pub fn begin_room(&mut self, room: &Room) {
        let position = self.positions.entry(room.id).or_default();
        position.opened = true;
        position.unread = UnreadBoundary::opening(room);
    }

    pub fn jump_to_end(&mut self, room_id: i64) {
        self.positions.entry(room_id).or_default().jump = Some(Jump::End);
    }

    pub fn jump_to_message(&mut self, room_id: i64, message_id: u64) {
        self.positions.entry(room_id).or_default().jump = Some(Jump::Message(message_id));
    }
}

impl Position {
    fn ensure_opening(&mut self, room: &Room) {
        if self.opened {
            return;
        }
        self.opened = true;
        self.unread = UnreadBoundary::opening(room);
    }

    fn unread_anchor(
        &mut self,
        messages: &[Message],
        remote_target: Option<&str>,
        pending: bool,
    ) -> Option<u64> {
        self.unread
            .as_mut()
            .and_then(|boundary| boundary.resolve(messages, remote_target, pending))
    }

    fn after_layout(&mut self, ui: &mut Ui<'_>, list: &Response, room: &Room) -> bool {
        // 只在检索跳转或重建列表时查找消息；日常滚动不扫描整个会话。
        let jump = self.jump.take();
        let unread = self.unread.as_mut().filter(|u| !u.jumped);
        let target = match jump {
            Some(Jump::Message(id)) => Some((id, 0.0)),
            None if ui.scroll_metrics(list).is_none() => self.anchor,
            _ => None,
        };
        if let Some((id, offset)) = target
            && let Some(index) = room.messages.iter().position(|m| m.id == id)
        {
            ui.set_top_row(list, index, offset);
            return false;
        }
        // 只滚动到边界，不触发已读上报；默认贴底行为保持不变。
        if let Some(boundary) = unread
            && let Some(id) = boundary.anchor
            && jump_unread_button(ui)
        {
            boundary.jumped = true;
            self.jump = Some(Jump::Message(id));
            return false;
        }
        if matches!(jump, Some(Jump::End)) {
            ui.scroll_to_end(list);
        } else if !ui.is_scrolled_to_end(list) {
            let (index, offset) = ui.top_row(list);
            self.anchor = room.messages.get(index).map(|m| (m.id, offset));
            if !jump_button(ui, room.unread) {
                return false;
            }
            ui.scroll_to_end(list);
        }
        self.anchor = None;
        ui.window_focused() && room.unread > 0 && !room.manual_unread && !room.suppress_auto_read
    }

    /// 用户把列表滚到接近顶部时补一页旧消息。
    ///
    /// 只认落在列表上的向上滚动；进入会话、布局变更和程序跳转都不会自己翻历史。
    /// 失败后没有新滚动就不再重试，仍可由用户点按按钮重来。
    fn preload(&mut self, ui: &mut Ui<'_>, list: &Response, enabled: bool) -> bool {
        let Some(metrics) = ui.scroll_metrics(list) else {
            self.offset = None;
            self.scroll_up_until = None;
            return false;
        };
        let moved_up = self
            .offset
            .replace(metrics.offset)
            .is_some_and(|previous| metrics.offset < previous);
        if !enabled
            || !list.hovered()
            || !ui.window_focused()
            || ui.input().command
            || ui.input().pressed
            || ui.input().scroll > 0.0
        {
            self.scroll_up_until = None;
            return false;
        }
        let now = ui.elapsed();
        let scrolling_up = ui.input().scroll < 0.0;
        if scrolling_up {
            self.scroll_up_until = Some(now + Duration::from_millis(400));
        }
        // 提前约一屏补页。已贴顶或内容不足一屏时，向上滚也应生效，即使偏移没变。
        if metrics.offset <= metrics.viewport
            && ((scrolling_up && metrics.offset == 0.0)
                || (moved_up && self.scroll_up_until.is_some_and(|until| now <= until)))
        {
            self.scroll_up_until = None;
            return true;
        }
        false
    }

    fn highlight(&mut self, ui: &mut Ui<'_>) -> Option<u64> {
        if let Some(Jump::Message(id)) = self.jump {
            self.highlight = Some((id, ui.elapsed() + Duration::from_millis(1600)));
        }
        let (id, until) = self.highlight?;
        if until > ui.elapsed() {
            ui.request_repaint_after(until.checked_sub(ui.elapsed()).unwrap());
            Some(id)
        } else {
            self.highlight = None;
            None
        }
    }
}

/// 只改变相邻行的排版，保留每条消息的稳定键、选择、跳转和菜单。
fn continues(previous: &Message, current: &Message) -> bool {
    if current.sender_id <= 1
        || previous.sender_id != current.sender_id
        || previous.mine != current.mine
        || previous.author != current.author
        || previous.hidden
        || previous.system
        || previous.recalled()
        || current.hidden
        || current.system
        || current.recalled()
        || current.quote.is_some()
        || current.quote_id.is_some()
        || previous.timestamp_ms <= 0
        || current.timestamp_ms < previous.timestamp_ms
        || current.timestamp_ms - previous.timestamp_ms > 5 * 60 * 1000
    {
        return false;
    }
    let day = |ms| {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|time| time.with_timezone(&chrono::Local).date_naive())
    };
    day(previous.timestamp_ms).is_some_and(|date| Some(date) == day(current.timestamp_ms))
}

fn auto_scroll(ui: &mut Ui<'_>, list: &Response, position: &mut Position) {
    let pointer = ui.input().pointer;
    let inside = pointer.is_some_and(|(x, y)| {
        let rect = list.rect();
        x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h
    });
    if ui.input().middle_pressed && inside {
        if let Some((_, y)) = pointer {
            position.auto_scroll = Some(AutoScroll { center_y: y });
            ui.set_cursor(cpui::CursorIcon::ResizeVertical);
            ui.request_repaint();
        }
    }
    if !ui.input().middle_down {
        position.auto_scroll = None;
        return;
    }
    let Some(auto) = position.auto_scroll else {
        return;
    };
    let Some((_, y)) = pointer else {
        return;
    };
    if inside || position.auto_scroll.is_some() {
        ui.set_cursor(cpui::CursorIcon::ResizeVertical);
    }
    let distance = y - auto.center_y;
    let magnitude = (distance.abs() - 8.0).max(0.0);
    if magnitude == 0.0 {
        ui.request_repaint();
        return;
    }
    let speed = (magnitude * 0.18).min(36.0) * distance.signum();
    if speed < 0.0 {
        // 让历史预取逻辑把中键向上滚动视为真实用户滚动，触顶后继续请求更早消息。
        position.scroll_up_until = Some(ui.elapsed() + Duration::from_millis(400));
    }
    if let Some(metrics) = ui.scroll_metrics(list) {
        let offset = (metrics.offset + speed).clamp(0.0, metrics.max_offset());
        ui.set_scroll_offset(list, offset);
        ui.request_repaint();
    }
}

/// 只使用内置头像和示例文案。复用消息组、头像和正文的实际布局，不读当前聊天。
pub fn preview(
    ui: &mut Ui<'_>,
    reading: crate::preferences::Reading,
    colors: crate::chat::shell::ChatColors,
    images: bool,
    include_reply: bool,
) {
    let tr = crate::app::i18n::text(ui);
    let width = ui.available_width();
    let mut selection = crate::chat::message_ops::Selection::default();
    let mut preview_members = false;
    for (i, text) in [
        tr.preferences_sample_one,
        tr.preferences_sample_two,
        tr.preferences_sample_reply,
    ]
    .into_iter()
    .enumerate()
    {
        if i == 2 && !include_reply {
            break;
        }
        let mine = i == 2 || (!include_reply && reading.density.text_only());
        let name = if mine { tr.rail_me } else { "Mia" };
        let sender_id = if mine { 10001 } else { 10002 };
        let message = Message {
            id: i as u64 + 1,
            sender_id,
            mine,
            author: name.into(),
            avatar: name.chars().take(1).collect(),
            color: if mine { 0x4760D9 } else { 0xD47C54 },
            time: format!("10:0{i}"),
            text: text.into(),
            ..Default::default()
        };
        let joined = reading.merge && i == 1;
        let avatar = if images && reading.show_avatar() && !joined {
            crate::app::demo::avatar(sender_id, false)
        } else {
            None
        };
        card::show(
            ui,
            card::Options {
                width,
                reading: crate::preferences::Reading {
                    extra_gap: if i == 0 { 0 } else { reading.extra_gap },
                    ..reading
                },
                bubble_color: if mine { colors.sent } else { colors.received },
                joined,
                voices: &[],
            },
            avatar,
            None,
            actions::Actions {
                message: &message,
                room_messages: &[],
                selection: &mut selection,
                group: false,
                hide_images: true,
                preview: true,
                reply_author: colors.reply_author,
                reply_text: colors.reply_text,
                can_recall: false,
                member_roles: None,
                request_members: &mut preview_members,
                menu_open: &mut false,
                pending: None,
            },
        );
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    let Some(room_index) = windows::index(chat, ui.window()) else {
        return;
    };
    let recall = RecallPermission::new(chat, &chat.rooms[room_index]);
    let room_id = chat.rooms[room_index].id;
    let opening = !chat
        .history
        .positions
        .get(&room_id)
        .is_some_and(|position| position.opened);
    if opening && chat.rooms[room_index].unread > 0 && !chat.rooms[room_index].manual_unread {
        crate::chat::lookup::request_unread_target(chat, room_index);
    }
    let member_roles = chat
        .rooms
        .get(room_index)
        .map(|room| {
            room.messages
                .iter()
                .filter(|message| room.group && !message.mine && message.sender_id > 1)
                .filter_map(|message| {
                    crate::directory::moderation_roles(chat, room_index, message.sender_id)
                        .map(|roles| (message.sender_id, roles))
                })
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let room = &mut chat.rooms[room_index];
    let reading = chat.preferences.reading();
    // 历史加载策略只认已保存的偏好，避免独立窗口里未保存的勾选就改变加载行为。
    let committed = chat.preferences.committed_reading();
    let scroll_history = committed.optimize_method.preload_older();
    let bridge = chat.bridge.as_ref();
    let latest_paused = bridge.filter(|bridge| bridge.latest_history_paused(room));
    let can_page = scroll_history
        && room.has_older
        && bridge.is_none_or(|bridge| bridge.can_fetch_older_history(room));
    let pagination_busy = room.loading || room.lookup.seeking();
    let colors = chat.preferences.colors(ui.theme());
    let mut load = false;
    let mut retry_latest = false;
    let mut mark_read = false;
    let mut request_members = false;
    let mut menu_open = false;
    let mut fill_gap = false;
    let mut command = None;
    let mut requests = media::Requests::default();
    let quoted_sources = OnceCell::new();
    // 默认自动补图；偏好要求手动时只保留占位按钮，等用户点按。
    // 自动补图会发出不可撤销的远程请求：只看已保存的偏好，草稿不生效。
    let auto_images = !committed.manual_images;
    ui.key(("messages", room.id), |ui| {
        ui.column().fill().children(|ui| {
            if let Some(bridge) = latest_paused {
                ui.row().w_fill().h(38).center().gap(8).children(|ui| {
                    ui.text(tr.history_auto_paused).text_sm().muted();
                    retry_latest = ui
                        .button(tr.history_retry_latest)
                        .small()
                        .disabled(room.loading || !bridge.can_dispatch(room))
                        .clicked();
                });
            }
            if room.messages.is_empty() {
                ui.column().fill().center().gap(10).children(|ui| {
                    ui.text(tr.history_empty).muted();
                    if can_page {
                        load = older(ui, room.loading, pagination_busy);
                    }
                });
                return;
            }
            // 话题入口只读当前会话的已加载消息，无话题时不占位。
            crate::chat::topic::entry(ui, room);
            let history = &mut chat.history;
            let voice = &mut chat.voice;
            let voice_bridge = chat
                .bridge
                .as_ref()
                .and_then(|bridge| bridge.http_url(room.account));
            let pos = history.positions.entry(room.id).or_default();
            pos.ensure_opening(room);
            pos.page_starts.insert(room.messages[0].id);
            let unread_target = room.lookup.unread_target.clone();
            let unread_pending = room.lookup.unread_resolve.is_some();
            let unread_anchor =
                pos.unread_anchor(&room.messages, unread_target.as_deref(), unread_pending);
            let highlighted = pos.highlight(ui);
            let highlight = ui.theme().accent.alpha(0.15);
            let width = ui.available_width();
            let selection_active = room.selection.active();
            let mut selectable_rows = Vec::new();
            let list = ui
                .list(room.messages.len())
                .estimated_row_height(96)
                .fill()
                .stick_to_end();
            let list = if selection_active {
                list.scrollbar_gutter()
            } else {
                list
            };
            let list = list
                .row_key(|index| room.messages[index].id)
                .show(|ui, index| {
                    let message = &room.messages[index];
                    let quote_source =
                        (!message.system && !message.hidden && message.quote.is_some())
                            .then_some(message.quote_id.as_deref())
                            .flatten()
                            .filter(|id| !id.is_empty())
                            .and_then(|id| {
                                // 只索引此窗口绑定账号和会话的已加载消息；不信任嵌套引用里的 URL。
                                quoted_sources
                                    .get_or_init(|| {
                                        room.messages
                                            .iter()
                                            .enumerate()
                                            .filter(|(_, m)| {
                                                !m.remote_id.is_empty()
                                                    && !m.system
                                                    && !m.hidden
                                                    && m.visibility.redaction().is_none()
                                                    && (!m.images.is_empty() || m.file.is_some())
                                            })
                                            .map(|(index, m)| (m.remote_id.clone(), index))
                                            .collect::<HashMap<_, _>>()
                                    })
                                    .get(id)
                                    .filter(|&&source| source != index)
                                    .map(|&source| &room.messages[source])
                            });
                    let voices: Vec<_> = if message.hidden || message.system {
                        Vec::new()
                    } else {
                        message
                            .downloads
                            .iter()
                            .enumerate()
                            .filter(|(_, file)| crate::media::voice::is_audio(file))
                            .map(|(slot, file)| {
                                let target = crate::media::voice::PlayTarget::Message(
                                    room.account,
                                    room.id,
                                    message.id,
                                    slot,
                                );
                                (slot, voice.tile(ui, target, &file.url, voice_bridge))
                            })
                            .collect()
                    };
                    let page_start = pos.page_starts.contains(&message.id);
                    let gap_before = index > 0 && room.lookup.gap_before(message.id);
                    let joined = reading.merge
                        && !page_start
                        && index > 0
                        && !gap_before
                        // 未读分隔线是一个新组的开始，不与更早的发言合并。
                        && unread_anchor != Some(message.id)
                        && continues(&room.messages[index - 1], message);
                    let avatar = if reading.show_avatar()
                        && !joined
                        && (!message.system || message.recalled())
                        && !message.hidden
                    {
                        crate::media::avatars::for_room(
                            chat.bridge.as_ref(),
                            &chat.preferences,
                            room,
                            Some(message.sender_id),
                        )
                    } else {
                        None
                    };
                    ui.column()
                        .w_fill()
                        .when(
                            highlighted == Some(message.id) || room.selection.selected(message.id),
                            |row| row.bg(highlight),
                        )
                        .children(|ui| {
                            // 分页说明只属于列表最上方；旧页边界保留等高占位以稳定前插锚点，但不再重复显示文字。
                            if page_start {
                                ui.row().w_fill().h(44).center().children(|ui| {
                                    if index > 0 {
                                        return;
                                    }
                                    if can_page {
                                        load |= older(ui, room.loading, pagination_busy);
                                    } else {
                                        let label = if room.has_older {
                                            tr.history_earlier
                                        } else {
                                            tr.history_start
                                        };
                                        ui.text(label).muted().text_sm();
                                    }
                                });
                            }
                            if gap_before {
                                ui.row().w_fill().h(34).center().gap(8).children(|ui| {
                                    ui.text("部分历史消息未加载，记录不连续").text_sm().muted();
                                    if !pagination_busy
                                        && ui.button("加载中间历史").small().clicked()
                                    {
                                        fill_gap = true;
                                    }
                                });
                            }
                            if unread_anchor == Some(message.id) {
                                unread_separator(ui);
                            }
                            let (action, row) = card::show(
                                ui,
                                card::Options {
                                    width,
                                    reading,
                                    bubble_color: if message.mine {
                                        colors.sent
                                    } else {
                                        colors.received
                                    },
                                    joined,
                                    voices: &voices,
                                },
                                avatar,
                                Some(media::Photo {
                                    messages: &room.messages,
                                    quote_source,
                                    origin: Origin {
                                        account: room.account,
                                        room: room.id,
                                        message: message.id,
                                    },
                                    requests: &mut requests,
                                    interactive: !selection_active,
                                    auto: auto_images,
                                    images: &mut chat.thumbnails,
                                    viewer: &mut chat.viewer,
                                    system_viewer: committed.system_image_viewer,
                                    allow_multiple_image_windows: committed
                                        .allow_multiple_image_windows,
                                    download_limit: committed.chat_image_limit_bytes(),
                                }),
                                actions::Actions {
                                    preview: false,
                                    message,
                                    room_messages: &room.messages,
                                    selection: &mut room.selection,
                                    group: room.group,
                                    hide_images: chat.preferences.hide_images,
                                    reply_author: colors.reply_author,
                                    reply_text: colors.reply_text,
                                    can_recall: recall.check(message).is_ok(),
                                    member_roles: member_roles.get(&message.sender_id).copied(),
                                    request_members: &mut request_members,
                                    menu_open: &mut menu_open,
                                    pending: None,
                                },
                            );
                            if let Some(action) = action {
                                command = Some((index, action));
                            }
                            if selection_active
                                && crate::chat::message_ops::Selection::selectable(message)
                            {
                                selectable_rows.push((message.id, row.rect()));
                            }
                        });
                });
            auto_scroll(ui, &list, pos);

            let jumping = pos.jump.is_some();
            // 受保护的会话可能只显示一条最新消息，不把贴底视为已经看过整页。
            mark_read = pos.after_layout(ui, &list, room) && latest_paused.is_none();
            let auto_page = can_page
                && latest_paused.is_none()
                && !pagination_busy
                && !menu_open
                && !jumping
                && pos.jump.is_none()
                && !load;
            load |= pos.preload(ui, &list, auto_page);
            chat.viewer.finish_list(ui, &list);
            selection::update(ui, &list, &selectable_rows, &mut room.selection, menu_open);
        });
    });
    // 话题面板只读：点“查看”后按本地行键定位根消息。
    if let Some(id) = crate::chat::topic::show(ui, room) {
        chat.history.jump_to_message(room.id, id);
        ui.request_repaint();
    }
    if fill_gap {
        if !crate::chat::lookup::fill_gap(chat, room_index) {
            ui.toast("无法继续加载这段历史，请重新定位").warning();
        }
        ui.request_repaint();
    }
    if request_members
        && chat.is_live()
        && let Some(room) = chat.rooms.get(room_index)
        && room.group
        && crate::directory::roster_view(chat, crate::directory::Key::of(room)).state
            == crate::directory::RosterState::Missing
    {
        // 消息菜单真正展开时才请求群成员角色，避免仅打开会话就额外拉取成员列表。
        let _ = crate::directory::load_members(chat, room_index, false);
    }
    if mark_read && let Err(error) = crate::chat::shell::mark_read(chat, room_index) {
        chat.status = error.into();
    }
    if let Some((row, action)) = command {
        actions::handle(ui, chat, room_index, row, action);
    }
    external_dialog(ui, chat, room_index);
    if let Some((message_id, slot)) = requests.clicked {
        chat.load_picture(room_index, message_id, slot);
        if chat.is_demo() {
            ui.request_repaint();
        }
    }
    if let Some((message_id, slot)) = requests.save_original {
        crate::media::original_save::choose(ui, chat, room_index, message_id, slot);
    }
    if let Some((message, index)) = requests.force_preview
        && let (Some(bridge), Some(room)) = (&mut chat.bridge, chat.rooms.get_mut(room_index))
        && let Err(error) = bridge.force_picture_preview(
            room,
            crate::media::Request {
                message,
                index,
                quality: crate::media::Quality::Original,
            },
        )
    {
        ui.toast(error).warning();
    }
    if !requests.auto.is_empty() {
        // 同一行在一次布局里可能被测量多次，先归并再提交。
        // 消息按时间从旧到新绘制，但图片名额优先给最新消息，避免滚到历史顶部时
        // 旧图片抢占全部并发槽位，导致刚进入视口的新图片迟迟不显示。
        requests
            .auto
            .sort_unstable_by(|left, right| right.cmp(left));
        requests.auto.dedup();
        if media::auto_load(chat, room_index, &requests.auto) {
            ui.request_repaint();
        }
    }
    // 系统查看器待打开项：等真实原图（不是预览）到位后再交系统程序打开。
    crate::media::viewer::service_system_open(ui, chat);
    if retry_latest {
        chat.retry_latest_history(room_index);
        ui.request_repaint();
    } else if load {
        chat.load_older_at(room_index);
        ui.request_repaint();
    }
}

fn external_dialog(ui: &mut Ui<'_>, chat: &mut Chat, room_index: usize) {
    let Some(confirm) = chat.history.external_confirm else {
        return;
    };
    if confirm.room != chat.rooms[room_index].id {
        ui.close_dialog(EXTERNAL_DIALOG);
        chat.history.external_confirm = None;
        return;
    }
    let raw = chat.rooms[room_index]
        .messages
        .iter()
        .find(|message| message.id == confirm.message && !message.system && !message.hidden)
        .and_then(|message| message.images.get(confirm.slot))
        .filter(|picture| picture.remote.is_none())
        .and_then(|picture| picture.external.clone());
    let Some(raw) = raw else {
        ui.close_dialog(EXTERNAL_DIALOG);
        chat.history.external_confirm = None;
        return;
    };
    let result = ui
        .dialog(EXTERNAL_DIALOG)
        .title("手动显示外部图片？")
        .children(|ui| {
            ui.text("将直接向下面这个外部地址请求图片，可能访问本机、内网或第三方服务，请确认来源可信。")
                .w_fill()
                .text_sm()
                .muted()
                .line_clamp(3);
            ui.text(&raw)
                .w_fill()
                .text_sm()
                .line_clamp(5)
                .selectable();
            ui.row().w_fill().gap(6).children(|ui| {
                if ui.button("复制链接").ghost().clicked() {
                    ui.copy_text(&raw);
                    ui.toast("已复制链接");
                }
                ui.spacer();
                let cancel = ui.button("取消").clicked();
                let confirm = ui.button("确认显示").primary().clicked();
                (cancel, confirm)
            })
        });
    if ui.dialog_dismissed(EXTERNAL_DIALOG) || result.is_none() {
        chat.history.external_confirm = None;
        return;
    }
    match result {
        Some((true, _)) => {
            ui.close_dialog(EXTERNAL_DIALOG);
            chat.history.external_confirm = None;
        }
        Some((_, true)) => {
            ui.close_dialog(EXTERNAL_DIALOG);
            chat.history.external_confirm = None;
            actions::load_external(ui, chat, room_index, confirm.message, confirm.slot);
        }
        _ => {}
    }
}

fn older(ui: &mut Ui<'_>, loading: bool, busy: bool) -> bool {
    let tr = crate::app::i18n::text(ui);
    ui.button(if loading {
        tr.history_loading
    } else {
        tr.history_load
    })
    .icon(IconName::ArrowUp)
    .small()
    .ghost()
    .disabled(busy)
    .clicked()
}

fn unread_separator(ui: &mut Ui<'_>) {
    let accent = ui.theme().accent;
    ui.row().w_fill().h(28).center().children(|ui| {
        ui.text("以下为未读消息").text_sm().text_color(accent);
    });
}

fn jump_unread_button(ui: &mut Ui<'_>) -> bool {
    ui.row()
        .absolute()
        .right(18)
        .top(12)
        .rounded_md()
        .shadow_md()
        .children(|ui| {
            ui.button("跳到首条未读")
                .small()
                .icon(IconName::ArrowUp)
                .outline()
                .clicked()
        })
}

fn jump_button(ui: &mut Ui<'_>, unread: usize) -> bool {
    let tr = crate::app::i18n::text(ui);
    let label = if unread > 0 {
        tr.message_count(unread)
    } else {
        tr.history_bottom.to_owned()
    };
    ui.row()
        .absolute()
        .right(18)
        .bottom(12)
        .rounded_md()
        .shadow_md()
        .children(|ui| {
            let button = ui.button(label).small().icon(IconName::ArrowDown);
            if unread > 0 {
                button.primary()
            } else {
                button.outline()
            }
            .clicked()
        })
}
