//! 卡片和可返回的详情。窗口关闭、来源失效或用户离开会话后，不再保留图片任务。

use std::{mem, slice, time::Duration};

use cpui::{IconName, Shortcut, Ui};

use crate::chat::forward::{Card, Page, State, View, details, open_by_res_id, open_manual};
use crate::{
    app::windows,
    media::Thumbnails,
    model::{Chat, Message},
};

const DIALOG: &str = "forward-details";
const MANUAL_DIALOG: &str = "forward-open-res-id";
const MAX_DEPTH: usize = 16;

impl Card {
    pub fn show(&self, ui: &mut Ui<'_>) -> bool {
        for line in &self.0.preview {
            ui.text(line).text_sm().muted().line_clamp(1);
        }
        ui.button("查看合并转发")
            .small()
            .outline()
            .icon(IconName::File)
            .clicked()
    }
}

#[derive(Default)]
enum Action {
    #[default]
    None,
    Close,
    Enter(Card),
    Back,
    Retry,
    OpenManual,
    Image(u64, usize),
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let window = ui.window();
    if ui.shortcut_pressed(Shortcut::command('m').shift()) {
        open_manual(chat, window);
    }
    show_manual_prompt(ui, chat);
    let Some(mut view) = chat.forward.views.remove(&window) else {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    };
    let Some(index) = view.source(chat, window) else {
        ui.close_dialog(DIALOG);
        return;
    };
    if mem::take(&mut view.opening) {
        ui.open_dialog(DIALOG);
    }
    view.loader.poll(slice::from_mut(&mut view.page.room));
    let mut action = Action::Close;
    ui.dialog(DIALOG).title("合并转发").children(|ui| {
        let height = (ui.window_size().1 - 144.).clamp(260., 580.);
        ui.column().w_fill().h(height).gap(8).children(|ui| {
            action = view.contents(ui, chat.bridge.is_some(), &mut chat.thumbnails);
        });
    });
    match action {
        Action::Close => {
            ui.close_dialog(DIALOG);
            return;
        }
        Action::None => {}
        Action::Image(message, slot) => {
            if let Some(bridge) = &mut chat.bridge
                && let Err(error) = bridge.load_forward_picture(
                    &mut view.loader,
                    &mut view.page.room,
                    message,
                    slot,
                )
            {
                ui.toast(error);
            }
        }
        Action::Enter(card) => {
            if view.parents.len() + 1 >= MAX_DEPTH {
                ui.toast("嵌套层数过多");
            } else {
                let next = Page::begin(chat, index, card, false);
                view.cancel_images();
                view.parents.push(mem::replace(&mut view.page, next));
            }
        }
        Action::Back => {
            if let Some(parent) = view.parents.pop() {
                view.cancel_images();
                view.page = parent;
            }
        }
        Action::Retry => {
            view.page = Page::begin(chat, index, view.page.card.clone(), true);
        }
        Action::OpenManual => {
            ui.close_dialog(DIALOG);
            open_manual(chat, window);
            return;
        }
    }
    chat.forward.views.insert(window, view);
}

fn show_manual_prompt(ui: &mut Ui<'_>, chat: &mut Chat) {
    let window = ui.window();
    let Some(mut prompt) = chat.forward.prompts.remove(&window) else {
        if ui.is_dialog_open(MANUAL_DIALOG) {
            ui.close_dialog(MANUAL_DIALOG);
        }
        return;
    };
    let Some(index) = windows::index(chat, window) else {
        ui.close_dialog(MANUAL_DIALOG);
        return;
    };
    if chat.rooms[index].account != prompt.account {
        ui.close_dialog(MANUAL_DIALOG);
        return;
    }
    if mem::take(&mut prompt.opening) {
        ui.open_dialog(MANUAL_DIALOG);
    }
    let mut open = false;
    let mut submit = false;
    let mut close = false;
    ui.dialog(MANUAL_DIALOG)
        .title("按资源 ID 查看合并转发")
        .children(|ui| {
            open = true;
            ui.column().w(380).gap(10).children(|ui| {
                ui.text("输入合并转发的 res_id（可选填文件名），立即拉取聊天记录。")
                    .text_sm()
                    .muted();
                let id_input = ui
                    .text_input(&mut prompt.res_id)
                    .placeholder("输入 res_id")
                    .aria_label("合并转发资源 ID")
                    .w_fill()
                    .response();
                if id_input.submitted() {
                    submit = true;
                }
                if id_input.changed() {
                    prompt.error = None;
                }
                let file_input = ui
                    .text_input(&mut prompt.file_name)
                    .placeholder("文件名（可选，嵌套转发使用）")
                    .aria_label("合并转发文件名")
                    .w_fill()
                    .response();
                if file_input.submitted() {
                    submit = true;
                }
                if file_input.changed() {
                    prompt.error = None;
                }
                if let Some(error) = prompt.error {
                    let danger = ui.theme().danger;
                    ui.text(error).text_sm().text_color(danger);
                }
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.spacer();
                    if ui.button("取消").ghost().clicked() {
                        close = true;
                    }
                    if ui
                        .button("查看记录")
                        .primary()
                        .icon(IconName::File)
                        .clicked()
                    {
                        submit = true;
                    }
                });
            });
        });
    if !open || close {
        ui.close_dialog(MANUAL_DIALOG);
        return;
    }
    if submit {
        let file = (!prompt.file_name.trim().is_empty()).then(|| prompt.file_name.clone());
        match open_by_res_id(chat, window, index, prompt.res_id.clone(), file) {
            Ok(()) => {
                ui.close_dialog(MANUAL_DIALOG);
                return;
            }
            Err(error) => prompt.error = Some(error),
        }
    }
    chat.forward.prompts.insert(window, prompt);
}

impl View {
    fn cancel_images(&mut self) {
        let room = &mut self.page.room;
        self.loader.cancel(room.account, slice::from_mut(room));
    }

    fn contents(&mut self, ui: &mut Ui<'_>, online: bool, images: &mut Thumbnails) -> Action {
        let mut action = Action::None;
        let page = &mut self.page;
        let depth = self.parents.len() + 1;
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if depth > 1 && ui.button("返回上层").small().outline().clicked() {
                action = Action::Back;
            }
            let label = if matches!(page.state, State::Ready) {
                format!("第 {depth} 层 · {} 条", page.room.messages.len())
            } else {
                format!("第 {depth} 层")
            };
            ui.text(label).text_sm().muted();
            ui.spacer();
            if ui
                .button("按 ID 打开")
                .small()
                .outline()
                .tooltip("按 res_id 查看其他合并转发 · Ctrl+Shift+M")
                .clicked()
            {
                action = Action::OpenManual;
            }
            if ui.button("关闭").small().ghost().clicked() {
                action = Action::Close;
            }
        });
        // 协议本身有超时通知；即使命令通道未收到通知也允许恢复。
        if let State::Loading(start) = page.state {
            let left = Duration::from_secs(35).saturating_sub(start.elapsed());
            if left.is_zero() {
                page.state = State::Error("获取聊天记录超时");
            } else {
                ui.request_repaint_after(left);
            }
        }
        match page.state {
            State::Loading(_) => {
                ui.column().fill().center().gap(8).children(|ui| {
                    ui.spinner();
                    ui.text("正在获取聊天记录…").muted();
                });
            }
            State::Error(error) => {
                ui.column().fill().center().gap(8).children(|ui| {
                    ui.text(error).muted();
                    if online
                        && !page.card.0.id.is_empty()
                        && ui.button("重试").icon(IconName::Refresh).clicked()
                    {
                        action = Action::Retry;
                    }
                });
            }
            State::Ready => ui.key(page.token, |ui| {
                page.list(ui, images, &mut action, online);
            }),
        }
        action
    }
}

impl Page {
    fn list(
        &mut self,
        ui: &mut Ui<'_>,
        images: &mut Thumbnails,
        action: &mut Action,
        online: bool,
    ) {
        let messages = &self.room.messages;
        let mut jump = None;
        let highlight = ui.theme().accent.alpha(0.13);
        let list = ui
            .list(messages.len())
            .estimated_row_height(86)
            .fill()
            .row_key(|i| messages[i].id)
            .show(|ui, i| {
                let msg = &messages[i];
                ui.column()
                    .w_fill()
                    .px(8)
                    .py(9)
                    .gap(5)
                    .when(self.highlight == Some(i), |row| row.bg(highlight))
                    .children(|ui| {
                        if msg.system {
                            ui.text(&msg.text).muted();
                            return;
                        }
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            let width = (ui.available_width() - 145.).max(50.);
                            ui.column().max_w(width).children(|ui| {
                                ui.text(&msg.author)
                                    .font_semibold()
                                    .truncate()
                                    .tooltip(&msg.author);
                            });
                            ui.text(&msg.time).text_size(12).muted();
                        });
                        if let Some(id) = &msg.quote_id {
                            if let Some(target) = details::target(messages, id) {
                                let source = &messages[target];
                                let body = if source.text.is_empty() {
                                    source.file.as_deref().unwrap_or("[图片]")
                                } else {
                                    &source.text
                                };
                                ui.text(format!(
                                    "{}：{}",
                                    source.author,
                                    body.chars().take(80).collect::<String>()
                                ))
                                .text_sm()
                                .muted()
                                .line_clamp(2);
                                if ui
                                    .button("定位引用")
                                    .small()
                                    .ghost()
                                    .icon(IconName::Quote)
                                    .clicked()
                                {
                                    jump = Some(target);
                                }
                            } else {
                                ui.text("引用内容不在本层或不可见").text_sm().muted();
                            }
                        }
                        if !msg.text.is_empty()
                            && (msg.forward.is_none() || msg.text != "[合并转发]")
                        {
                            ui.text(&msg.text)
                                .text_size(15)
                                .line_height(22)
                                .selectable();
                        }
                        if let Some(file) = &msg.file {
                            ui.row().gap(6).children(|ui| {
                                ui.icon(IconName::File);
                                ui.text(file).selectable();
                            });
                        }
                        pictures(ui, images, msg, action, online);
                        if let Some(card) = &msg.forward
                            && card.show(ui)
                        {
                            *action = Action::Enter(card.clone());
                        }
                    });
            });
        if let Some(target) = jump {
            self.highlight = Some(target);
            ui.set_top_row(&list, target, 0.);
            ui.request_repaint();
        } else if ui.scroll_metrics(&list).is_none() {
            if let Some((index, offset)) = self.anchor {
                ui.set_top_row(&list, index, offset);
            }
        } else {
            self.anchor = Some(ui.top_row(&list));
        }
    }
}

fn pictures(
    ui: &mut Ui<'_>,
    images: &mut Thumbnails,
    msg: &Message,
    action: &mut Action,
    online: bool,
) {
    for (slot, picture) in msg.images.iter().enumerate() {
        if let Some(bytes) = &picture.bytes {
            if let Some(bitmap) = images.get(bytes) {
                let (w, h) = bitmap.size();
                let scale = (ui.available_width() / w as f32)
                    .min(320. / h as f32)
                    .min(1.);
                ui.image(&bitmap)
                    .size(w as f32 * scale, h as f32 * scale)
                    .alt("转发图片");
            } else {
                ui.text("图片无法显示").text_sm().muted();
            }
        } else if picture.loading {
            ui.spinner();
        } else if picture.remote.is_some() && online {
            let label = if let Some(error) = picture.error {
                ui.text(error).text_sm().muted();
                "重试加载图片"
            } else {
                "加载图片"
            };
            if ui
                .button(format!("{label} {}/{}", slot + 1, msg.images.len()))
                .small()
                .outline()
                .clicked()
            {
                *action = Action::Image(msg.id, slot);
            }
        } else {
            ui.text(picture.error.unwrap_or("图片不可用"))
                .text_sm()
                .muted();
        }
    }
}
