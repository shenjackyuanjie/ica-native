//! 话题面板：只读列出当前会话的接龙话题，点击定位根消息。

use std::collections::HashMap;

use cpui::{IconName, Ui};

use crate::chat::topic::{MIN_REPLIES, Topic, collect};
use crate::model::{Message, Room};

/// 话题面板的对话框键；同一窗口同时只开一个话题面板。
const DIALOG: &str = "topics";

/// 消息区上方的话题入口；没有话题时不占位，避免留下点不动的按钮。
pub fn entry(ui: &mut Ui<'_>, room: &Room) {
    let replies = room
        .messages
        .iter()
        .filter(|message| message.quote_id.as_deref().is_some_and(|id| !id.is_empty()))
        .count();
    if replies < MIN_REPLIES {
        return;
    }
    let topics = collect(&room.messages);
    if topics.is_empty() {
        return;
    }
    ui.row().w_fill().px(14).pt(8).children(|ui| {
        if ui
            .button(format!("话题 {}", topics.len()))
            .small()
            .icon(IconName::ListTree)
            .outline()
            .tooltip("查看本会话的接龙话题")
            .clicked()
        {
            ui.open_dialog(DIALOG);
        }
    });
}

/// 话题面板；返回点击“查看”后要定位的本地消息行键。
#[must_use]
pub fn show(ui: &mut Ui<'_>, room: &Room) -> Option<u64> {
    if !ui.is_dialog_open(DIALOG) {
        return None;
    }
    let topics = collect(&room.messages);
    let index: HashMap<u64, &Message> = room
        .messages
        .iter()
        .map(|message| (message.id, message))
        .collect();
    let mut jump = None;
    ui.sheet(DIALOG)
        .title("接龙话题")
        .description("引用同一条消息的回复会聚成一个话题。")
        .size(360.0)
        .children(|ui| {
            if topics.is_empty() {
                empty(ui);
                return;
            }
            ui.scroll().fill().gap(8).children(|ui| {
                for topic in &topics {
                    if card(ui, topic, &index) {
                        jump = topic.root.or_else(|| topic.replies.first().copied());
                    }
                }
            });
        });
    if jump.is_some() {
        ui.close_dialog(DIALOG);
    }
    jump
}

fn empty(ui: &mut Ui<'_>) {
    let muted = ui.theme().muted_foreground;
    ui.column()
        .w_fill()
        .py(28)
        .gap(6)
        .items_center()
        .children(|ui| {
            ui.icon(IconName::ListTree).size(28).text_color(muted);
            ui.text("当前会话还没有接龙话题").muted();
            ui.text("至少两条消息引用同一条消息后，这里会列出它们。")
                .muted()
                .text_sm();
        });
}

/// 一张话题卡：根消息作者与摘要、参与人数、最后回复时间。
fn card(ui: &mut Ui<'_>, topic: &Topic, index: &HashMap<u64, &Message>) -> bool {
    let t = ui.theme();
    let root = topic.root.and_then(|id| index.get(&id).copied());
    let last = topic.replies.last().and_then(|id| index.get(id).copied());
    let author = root.map_or("未知消息", |message| message.author.as_str());
    let summary = root.map_or_else(|| "原消息不在已加载的历史里".to_owned(), summary_of);
    let mut open = false;
    ui.column()
        .w_fill()
        .p(10)
        .gap(4)
        .rounded_md()
        .bg(t.muted)
        .children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(author).text_sm().font_semibold().truncate();
                ui.spacer();
                if let Some(message) = last
                    && !message.time.is_empty()
                {
                    ui.text(&message.time)
                        .muted()
                        .text_size(11)
                        .tabular_nums(true);
                }
            });
            ui.text(summary).text_sm().truncate();
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(format!(
                    "{} 条回复 · {} 人参与",
                    topic.replies.len(),
                    topic.participants
                ))
                .muted()
                .text_size(11);
                ui.spacer();
                open = ui
                    .button("查看")
                    .small()
                    .ghost()
                    .tooltip("定位到话题根消息")
                    .clicked();
            });
        });
    open
}

/// 根消息摘要：正文优先，只有附件时给出可读的类型提示。
fn summary_of(message: &Message) -> String {
    let text = one_line(&message.text);
    if !text.is_empty() {
        return text;
    }
    if !message.images.is_empty() {
        return "[图片]".to_owned();
    }
    match &message.file {
        Some(file) => format!("[文件] {file}"),
        None => "[非文字消息]".to_owned(),
    }
}

/// 根消息摘要：解码 @ 标记，压成一行，最多 60 字。
fn one_line(text: &str) -> String {
    crate::chat::history::readable(text)
        .chars()
        .take(60)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect()
}
