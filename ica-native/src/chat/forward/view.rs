//! 独立、只读的合并转发窗口，以及聊天中的整张转发卡片。

use std::time::Duration;

use cpui::{CursorIcon, IconName, Key, Options, Response, Shortcut, Ui};

use super::{
    Card, ImageSource, Page, Prompt, State, View, details, manual_card, open_details, open_manual,
};
use crate::{
    app::windows,
    chat::history::{self, BodyAction, BodyInteraction, ImageRequests, show_body},
    media::{Quality, Request, Thumbnails, avatars, viewer},
    model::{Chat, Message, Room},
};

const TITLE: &str = "查看转发的消息记录";
const MAX_DEPTH: usize = 16;

impl Card {
    pub fn show_plain(
        &self,
        ui: &mut Ui<'_>,
        width: f32,
        interactive: bool,
        context: impl FnMut(&mut Ui<'_>, &Response),
    ) -> bool {
        let label = crate::app::i18n::text(ui).plain_forward;
        let title = self.0.title.as_deref().unwrap_or(label);
        let ink = ui.theme().accent;
        let width = width.min(360.0);
        let (button, block) = ui
            .column()
            .max_w(width)
            .gap(1)
            .children_with_response(|ui| {
                ui.text(title)
                    .text_sm()
                    .font_semibold()
                    .text_color(ink)
                    .truncate();
                let lines = if self.0.preview.is_empty() {
                    self.0.footer.as_slice()
                } else {
                    &self.0.preview
                };
                for line in lines {
                    if line != title && line != label {
                        ui.text(line).text_sm().muted().truncate();
                    }
                }
                ui.button("")
                    .link()
                    .disabled(!interactive)
                    .absolute()
                    .inset(0)
                    .aria_label(if title == label {
                        label.to_owned()
                    } else {
                        format!("{label}：{title}")
                    })
                    .response()
            });
        card_interaction(ui, interactive, &button, &block, context)
    }

    pub fn show(
        &self,
        ui: &mut Ui<'_>,
        interactive: bool,
        context: impl FnMut(&mut Ui<'_>, &Response),
    ) -> bool {
        let theme = ui.theme();
        let title = self.0.title.as_deref().unwrap_or("聊天记录");
        let footer = self.0.footer.as_deref().unwrap_or("聊天记录");
        let (button, card) = ui
            .column()
            .w_fill()
            .max_w(360)
            .rounded(9)
            .bg(theme.muted)
            .children_with_response(|ui| {
                ui.column().w_fill().px(14).py(9).gap(3).children(|ui| {
                    ui.text(title)
                        .text_size(17)
                        .font_semibold()
                        .truncate()
                        .w_fill();
                    for line in &self.0.preview {
                        ui.text(line).text_sm().muted().truncate().w_fill();
                    }
                });
                ui.separator();
                ui.column().w_fill().px(14).py(6).children(|ui| {
                    ui.text(footer).text_size(12).muted().truncate().w_fill();
                });
                // 原生按钮保留键盘和辅助技术入口；指针其余热区由整卡容器响应。
                ui.button("")
                    .link()
                    .disabled(!interactive)
                    .absolute()
                    .inset(0)
                    .aria_label(format_args!("查看聊天记录：{title}"))
                    .response()
            });
        card_interaction(ui, interactive, &button, &card, context)
    }
}

fn card_interaction(
    ui: &mut Ui<'_>,
    interactive: bool,
    button: &Response,
    card: &Response,
    mut context: impl FnMut(&mut Ui<'_>, &Response),
) -> bool {
    if !interactive {
        return false;
    }
    // 右键只命中最内层控件；覆盖按钮与卡片留白都要绑定原消息菜单。
    context(ui, button);
    context(ui, card);
    if card.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    button.clicked() || card.clicked()
}

#[derive(Default)]
enum Action {
    #[default]
    None,
    Enter(Card),
    OpenPicture(u64, usize),
    OpenFlash(String),
    Back,
    Retry,
}

pub fn options(ui: &Ui<'_>) -> Options {
    windows::options(TITLE)
        .size(800, 720)
        .min_size(380, 320)
        .centered()
        .locale(ui.locale())
}

/// 返回是否接管了当前视口；普通聊天窗不渲染任何转发遮罩。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) -> bool {
    let window = ui.window();
    if let Some(prompt) = chat.forward.prompts.remove(&window) {
        show_prompt(ui, chat, prompt);
        return true;
    }
    if let Some(view) = chat.forward.views.remove(&window) {
        show_details(ui, chat, view);
        return true;
    }
    if ui.shortcut_pressed(Shortcut::command('m').shift()) {
        open_manual(ui, chat);
    }
    false
}

fn show_details(ui: &mut Ui<'_>, chat: &mut Chat, mut view: View) {
    let window = ui.window();
    let Some(index) = view.source.index(chat) else {
        ui.close_window();
        return;
    };
    let parent = view
        .parent
        .filter(|parent| ui.is_window_open(*parent) && chat.forward.views.contains_key(parent));
    let theme = ui.theme();
    let mut pictures = ImageRequests::default();
    let mut action = ui.column().fill().bg(theme.background).children(|ui| {
        let back = ui
            .row()
            .w_fill()
            .h(46)
            .px(14)
            .gap(8)
            .items_center()
            .bg(theme.surface)
            .children(|ui| {
                let back = parent.is_some()
                    && ui
                        .button("返回上层")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .clicked();
                ui.text("转发的消息记录").font_semibold();
                back
            });
        ui.separator();
        if back {
            return Action::Back;
        }
        view.page.contents(ui, chat, index, &mut pictures)
    });
    if matches!(action, Action::None) && ui.take_key(Key::Escape) {
        action = Action::Back;
    }
    match action {
        Action::Back => {
            if let Some(parent) = parent {
                // 已打开的同名视口只聚焦，原列表与滚动位置原封不动。
                ui.open_window(parent, options(ui));
            }
            ui.close_window();
            return;
        }
        Action::None => load_pictures(ui, chat, &mut view, pictures),
        Action::OpenPicture(message_id, slot) => {
            let room = &view.page.room;
            if let Some(message) = room
                .messages
                .iter()
                .find(|message| message.id == message_id)
            {
                chat.viewer.open(
                    ui,
                    viewer::Open {
                        source: viewer::Source::Forward(ImageSource {
                            window,
                            token: view.page.token,
                        }),
                        origin: viewer::Origin {
                            account: room.account,
                            room: room.id,
                            message: message_id,
                        },
                        message,
                        slot,
                    },
                    viewer::room_pictures(&room.messages),
                    chat.preferences
                        .committed_reading()
                        .allow_multiple_image_windows,
                );
            }
        }
        Action::OpenFlash(share) => {
            let account = chat.rooms[index].account;
            crate::features::resources::open_flash_share(ui, chat, account, share);
        }
        Action::Enter(card) => {
            if view.depth >= MAX_DEPTH {
                ui.toast("嵌套层数过多");
            } else {
                open_details(
                    ui,
                    chat,
                    index,
                    view.source.clone(),
                    card,
                    Some(window),
                    view.depth + 1,
                );
            }
        }
        Action::Retry => {
            view.page = Page::begin(chat, index, view.page.card.clone(), true);
        }
    }
    chat.forward.views.insert(window, view);
}

fn load_pictures(ui: &mut Ui<'_>, chat: &mut Chat, view: &mut View, mut pictures: ImageRequests) {
    let demo = chat.is_demo();
    let mut load = |message, index, quality| {
        let request = Request {
            message,
            index,
            quality,
        };
        if let Some(bridge) = &mut chat.bridge {
            return bridge.load_detached_picture(&mut view.loader, &mut view.page.room, request);
        }
        if demo && crate::app::demo::images::load(&mut view.page.room, request, u64::MAX).is_some()
        {
            return Ok(());
        }
        Err("图片不可用")
    };
    if let Some((message, index)) = pictures.clicked {
        match load(message, index, Quality::Original) {
            Ok(()) => ui.request_repaint(),
            Err(error) => {
                ui.toast(error);
            }
        }
    }
    let quality = if chat.preferences.committed_reading().original_images {
        Quality::Original
    } else {
        Quality::Preview
    };
    // 虚拟列表可能重复测量同一行；加载器忙时，下一次绘制仅重试仍在渲染范围内的槽位。
    pictures.auto.sort_unstable();
    pictures.auto.dedup();
    for (message, index) in pictures.auto {
        if load(message, index, quality).is_ok() {
            ui.request_repaint();
        }
    }
}

fn show_prompt(ui: &mut Ui<'_>, chat: &mut Chat, mut prompt: Prompt) {
    let window = ui.window();
    let Some(index) = prompt.source.index(chat) else {
        ui.close_window();
        return;
    };
    let mut close = false;
    let mut submit = false;
    ui.column().fill().p(16).gap(10).children(|ui| {
        ui.text("输入 Res ID 和可选的 m_fileName").muted();
        let id = ui
            .text_input(&mut prompt.res_id)
            .placeholder("Res ID")
            .aria_label("合并转发资源 ID")
            .w_fill()
            .response();
        let file = ui
            .text_input(&mut prompt.file_name)
            .placeholder("m_fileName（可选）")
            .aria_label("合并转发文件名")
            .w_fill()
            .response();
        if id.changed() || file.changed() {
            prompt.error = None;
        }
        if let Some(error) = prompt.error {
            let danger = ui.theme().danger;
            ui.text(error).text_sm().text_color(danger);
        }
        ui.row().w_fill().gap(8).children(|ui| {
            ui.spacer();
            close = ui.button("取消").ghost().clicked();
            submit = ui.button("打开").primary().clicked() || id.submitted() || file.submitted();
        });
    });
    if close || ui.take_key(Key::Escape) {
        ui.close_window();
        return;
    }
    if submit {
        match manual_card(&prompt.res_id, &prompt.file_name) {
            Ok(card) => {
                open_details(ui, chat, index, prompt.source, card, None, 1);
                ui.close_window();
                return;
            }
            Err(error) => prompt.error = Some(error),
        }
    }
    chat.forward.prompts.insert(window, prompt);
}

impl Page {
    fn contents(
        &mut self,
        ui: &mut Ui<'_>,
        chat: &mut Chat,
        index: usize,
        pictures: &mut ImageRequests,
    ) -> Action {
        let mut action = Action::None;
        // 协议本身有超时通知；即使命令通道未收到通知也允许恢复。
        if let State::Loading(start) = self.state {
            let left = Duration::from_secs(35).saturating_sub(start.elapsed());
            if left.is_zero() {
                self.state = State::Error("获取聊天记录超时");
            } else {
                ui.request_repaint_after(left);
            }
        }
        match self.state {
            State::Loading(_) => {
                ui.column().fill().center().gap(8).children(|ui| {
                    ui.spinner();
                    ui.text("正在获取聊天记录…").muted();
                });
            }
            State::Error(error) => {
                ui.column().fill().center().gap(8).children(|ui| {
                    ui.text(error).muted();
                    if chat.bridge.is_some()
                        && !self.card.0.id.is_empty()
                        && ui.button("重试").icon(IconName::Refresh).clicked()
                    {
                        action = Action::Retry;
                    }
                });
            }
            State::Ready => ui.key(self.token, |ui| {
                self.list(ui, chat, index, &mut action, pictures);
            }),
        }
        action
    }

    fn list(
        &mut self,
        ui: &mut Ui<'_>,
        chat: &mut Chat,
        index: usize,
        action: &mut Action,
        pictures: &mut ImageRequests,
    ) {
        let messages = &self.room.messages;
        let mut jump = None;
        let theme = ui.theme();
        let colors = chat.preferences.colors(theme);
        let list = ui
            .list(messages.len())
            .estimated_row_height(86)
            .fill()
            .row_key(|i| messages[i].id)
            .show(|ui, i| {
                let msg = &messages[i];
                if msg.system {
                    ui.row().w_fill().center().py(8).children(|ui| {
                        ui.text(&msg.text).text_sm().muted();
                    });
                    return;
                }
                let cap = (ui.available_width() - 88.).clamp(100., 620.);
                ui.row()
                    .w_fill()
                    .px(16)
                    .py(6)
                    .gap(9)
                    .items_start()
                    .children(|ui| {
                        avatar(ui, chat, &chat.rooms[index], msg);
                        ui.column()
                            .max_w(cap)
                            .px(12)
                            .py(8)
                            .gap(4)
                            .rounded(12)
                            .rounded_tl(4)
                            .bg(if self.highlight == Some(i) {
                                colors.received.mix(theme.accent, 0.22)
                            } else {
                                colors.received
                            })
                            .children(|ui| {
                                ui.text(&msg.author)
                                    .text_sm()
                                    .muted()
                                    .truncate()
                                    .tooltip(&msg.author);
                                if let Some(id) = &msg.quote_id {
                                    jump = quote(ui, messages, id).or(jump);
                                }
                                if let Some(share) =
                                    content(ui, chat, msg, cap - 24., pictures, action)
                                {
                                    *action = Action::OpenFlash(share);
                                }
                                if let Some(file) = &msg.file {
                                    ui.row().gap(8).py(4).items_center().children(|ui| {
                                        ui.icon(IconName::File).size(18).text_color(theme.accent);
                                        ui.text(file).selectable();
                                    });
                                }
                                if let Some(card) = &msg.forward
                                    && card.show(ui, true, |_, _| {})
                                {
                                    *action = Action::Enter(card.clone());
                                }
                                ui.column().w_fill().items_end().children(|ui| {
                                    ui.text(&msg.time).text_size(11).muted();
                                });
                            });
                    });
            });
        self.auto_scroll.update(ui, &list);
        if let Some(target) = jump {
            self.highlight = Some(target);
            ui.set_top_row(&list, target, 0.);
            ui.request_repaint();
        }
    }
}

fn avatar(ui: &mut Ui<'_>, chat: &Chat, room: &Room, msg: &Message) {
    use crate::chat::shell::AvatarShapeUi as _;
    let image = avatars::for_room(
        chat.bridge.as_ref(),
        &chat.preferences,
        room,
        Some(msg.sender_id),
    );
    let initial = msg.author.chars().next().unwrap_or('·').to_string();
    chat.preferences
        .reading()
        .avatar_shape
        .show(ui, &initial, 0x4789af, 32., image.as_ref());
}

fn quote(ui: &mut Ui<'_>, messages: &[Message], id: &str) -> Option<usize> {
    let Some(target) = details::target(messages, id) else {
        ui.text("引用内容不在本层或不可见").text_sm().muted();
        return None;
    };
    let source = &messages[target];
    let body = if source.text.is_empty() {
        source.file.as_deref().unwrap_or("[图片]")
    } else {
        &source.text
    };
    let body = history::readable(body);
    let background = ui.theme().muted;
    ui.column()
        .w_fill()
        .px(9)
        .py(6)
        .gap(2)
        .rounded(5)
        .bg(background)
        .children(|ui| {
            ui.text(&source.author)
                .text_sm()
                .font_medium()
                .truncate()
                .w_fill();
            ui.text(body.chars().take(80).collect::<String>())
                .text_sm()
                .muted()
                .line_clamp(2)
                .w_fill();
            ui.button("")
                .link()
                .absolute()
                .inset(0)
                .aria_label("定位引用")
                .tooltip("定位引用")
                .response()
                .clicked()
                .then_some(target)
        })
}

fn content(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    msg: &Message,
    width: f32,
    requests: &mut ImageRequests,
    action: &mut Action,
) -> Option<String> {
    let reading = chat.preferences.reading();
    let mut flash = None;
    // 独立转发窗口只读，没有主聊天消息菜单，直接在该条记录上切换。
    let key = ("markdown-original", msg.id);
    let original = msg.markdown && !msg.text.is_empty() && ui.local(key, || false);
    if msg.markdown && !msg.text.is_empty() {
        let toggle = if original {
            history::show_original(ui, &msg.text, width, true, |_, _| {})
        } else {
            ui.button(crate::app::i18n::text(ui).history_show_original)
                .small()
                .ghost()
                .clicked()
        };
        if toggle {
            ui.local_mut(key, || false, |state| *state = !original);
            ui.request_repaint();
        }
    }
    let mut body = |ui: &mut Ui<'_>, range: std::ops::Range<usize>| {
        if !original
            && !range.is_empty()
            && let Some(BodyAction::OpenFlash(share)) = show_body(
                ui,
                msg,
                range,
                BodyInteraction {
                    group: false,
                    enabled: true,
                },
                reading,
                width,
                |_, _| {},
            )
        {
            flash = Some(share);
        }
    };
    // 用户已主动打开独立记录；聊天排版不应代替独立的媒体设置。
    let hide_images = chat.preferences.hide_images;
    let online = chat.bridge.is_some()
        || (chat.is_demo()
            && msg
                .images
                .iter()
                .any(|p| crate::app::demo::images::Sample::of(p).is_some()));
    let auto = online && !chat.preferences.committed_reading().manual_images;
    let mut show_picture = |ui: &mut Ui<'_>, slot: usize| {
        let pic = &msg.images[slot];
        if picture(ui, &mut chat.thumbnails, msg, slot, width, online) {
            if pic.display_bytes().is_some() {
                *action = Action::OpenPicture(msg.id, slot);
            } else {
                requests.clicked = Some((msg.id, slot));
            }
        } else if auto && pic.display_bytes().is_none() && history::auto_ready(pic) {
            requests.auto.push((msg.id, slot));
        }
    };
    let slots = (!hide_images && !msg.markdown)
        .then(|| history::image_positions(msg))
        .flatten();
    if let Some(slots) = slots {
        for part in history::mixed_parts(msg.text.len(), slots) {
            match part {
                history::MixedPart::Text(range) => body(ui, range),
                history::MixedPart::Image(slot) => show_picture(ui, slot),
            }
        }
        return flash;
    }
    for range in super::body_ranges(&msg.text, msg.forward.as_ref()) {
        body(ui, range);
    }
    if hide_images {
        if !msg.images.is_empty() {
            ui.text(format_args!("已隐藏 {} 张图片", msg.images.len()))
                .text_sm()
                .muted();
        }
    } else {
        for slot in 0..msg.images.len() {
            show_picture(ui, slot);
        }
    }
    flash
}

fn picture(
    ui: &mut Ui<'_>,
    images: &mut Thumbnails,
    msg: &Message,
    slot: usize,
    width: f32,
    online: bool,
) -> bool {
    let picture = &msg.images[slot];
    if let Some(bytes) = picture.display_bytes() {
        if let Some(bitmap) = images.get(bytes) {
            let (w, h) = bitmap.size();
            let scale = (width / w as f32).min(320. / h as f32).min(1.);
            let (w, h) = (w as f32 * scale, h as f32 * scale);
            let (activated, tile) = ui.column().size(w, h).children_with_response(|ui| {
                ui.image(&bitmap).size(w, h).alt("转发图片");
                ui.button("")
                    .link()
                    .absolute()
                    .inset(0)
                    .aria_label(format_args!(
                        "查看转发图片 {}/{}",
                        slot + 1,
                        msg.images.len()
                    ))
                    .clicked()
            });
            // 合并转发详情中的图片与普通聊天共用同一份拖出实现，避免只能在普通消息里拖图。
            #[cfg(any(windows, target_os = "macos"))]
            history::drag_tile(ui, &tile, picture, crate::media::viewer::stage_image_file);
            if tile.hovered() {
                ui.set_cursor(CursorIcon::ZoomIn);
            }
            return activated || tile.clicked();
        }
        ui.text("图片无法显示").text_sm().muted();
    } else if picture.loading {
        ui.spinner();
    } else if picture.remote.is_some() && online {
        let label = if let Some(error) = picture.error {
            ui.text(error).text_sm().muted();
            "重试加载图片"
        } else {
            "加载图片"
        };
        return ui
            .button(format!("{label} {}/{}", slot + 1, msg.images.len()))
            .small()
            .outline()
            .clicked();
    } else {
        ui.text(picture.error.unwrap_or("图片不可用"))
            .text_sm()
            .muted();
    }
    false
}
