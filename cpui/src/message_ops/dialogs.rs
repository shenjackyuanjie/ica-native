//! 消息操作子弹窗：转发目标选择（逐条/合并+匿名）、结构化 JSON/XML 卡片发送、源码查看、表情回应选择与二次确认。

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use chrono::Local;
use cpui::{FileDialogOutcome, IconName, Ui};
use serde_json::{Value, json};

use crate::ica::{IcaCommand, types::message::Message as WireMessage};
use crate::model::{Chat, Message};

const FORWARD_DIALOG: &str = "ica-msg-forward-picker";
const RAW_CARD_DIALOG: &str = "ica-msg-raw-card";
const SOURCE_DIALOG: &str = "ica-msg-source-view";
const REACTION_DIALOG: &str = "ica-msg-reaction-picker";
const CONFIRM_DIALOG: &str = "ica-msg-confirm";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConfirmKind {
    RecallSingle(u64),
    DeleteSingle(u64),
    RecallBatch,
    DeleteBatch,
}

pub struct ConfirmDialog {
    pub local: u64,
    pub kind: ConfirmKind,
    pub opening: bool,
}

pub struct ForwardDialog {
    pub ids: Vec<u64>,
    pub merged: bool,
    pub hide_sender: bool,
    pub query: String,
    pub targets: HashSet<i64>,
    pub opening: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RawCardKind {
    Json,
    Xml,
}

pub struct RawCardDialog {
    pub kind: RawCardKind,
    pub content: String,
    pub error: Option<&'static str>,
    pub opening: bool,
}

pub struct SourceDialog {
    pub title: String,
    pub body: String,
    pub opening: bool,
}

pub struct ReactionDialog {
    pub local_id: u64,
    pub opening: bool,
}

pub const QUICK_REACTIONS: &[(&str, u8, &str, &str)] = &[
    ("424", 1, "👍", "赞"),
    ("66", 1, "❤️", "爱心"),
    ("63", 1, "🌹", "玫瑰"),
    ("277", 1, "🐶", "汪"),
    ("319", 1, "🎉", "比心/庆祝"),
    ("317", 1, "💯", "100分"),
    ("76", 1, "👏", "赞同"),
    ("128077", 2, "👍", "大拇指"),
    ("10084", 2, "❤️", "红心"),
    ("128514", 2, "😂", "笑哭"),
    ("128293", 2, "🔥", "火"),
    ("127881", 2, "🎉", "礼花"),
];

pub fn reaction_label(id: &str, kind: u8) -> String {
    if let Some((_, _, emoji, _)) = QUICK_REACTIONS
        .iter()
        .find(|(eid, ekind, _, _)| *eid == id && *ekind == kind)
    {
        return (*emoji).to_owned();
    }
    if kind == 2
        && let Ok(code) = id.parse::<u32>()
        && let Some(ch) = char::from_u32(code)
    {
        return ch.to_string();
    }
    format!("[{id}]")
}

pub fn show_all(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    show_confirm(ui, chat, index);
    show_forward(ui, chat, index);
    show_raw_card(ui, chat, index);
    show_source(ui, chat, index);
    show_reaction(ui, chat, index);
    handle_single_save(ui, chat, index);
    handle_batch_save(ui, chat, index);
}

fn handle_single_save(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let rid = chat.rooms[index].id;
    let Some((msg_id, slot)) = chat.rooms[index].selection.save_image else {
        return;
    };
    match ui.file_dialog_outcome(("msg-ops-save-single", rid)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            chat.rooms[index].selection.save_image = None;
            if let Some(path) = paths.first()
                && let Some(bytes) = chat.rooms[index]
                    .messages
                    .iter()
                    .find(|m| m.id == msg_id)
                    .and_then(|m| m.images.get(slot))
                    .and_then(|p| p.bytes.as_deref())
            {
                let res = std::fs::write(path, bytes);
                if res.is_ok() {
                    ui.toast("已保存图片").success();
                } else {
                    ui.toast("保存图片失败，请检查目录权限").warning();
                }
            }
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            chat.rooms[index].selection.save_image = None;
        }
        Some(_) | None => {}
    }
}

fn handle_batch_save(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let rid = chat.rooms[index].id;
    if !chat.rooms[index].selection.save_batch_pending {
        return;
    }
    match ui.file_dialog_outcome(("msg-ops-save-batch", rid)) {
        Some(FileDialogOutcome::Chosen(paths)) => {
            chat.rooms[index].selection.save_batch_pending = false;
            if let Some(folder) = paths.first() {
                let selected_ids = chat.rooms[index].selection.ids.clone();
                let msgs: Vec<Message> = chat.rooms[index]
                    .messages
                    .iter()
                    .filter(|m| !m.system && !m.hidden && selected_ids.contains(&m.id))
                    .cloned()
                    .collect();
                match save_selected_images(folder, &msgs) {
                    Ok(0) => {
                        ui.toast("所选消息中没有已加载的本地图片").warning();
                    }
                    Ok(n) => {
                        chat.rooms[index].selection.ids.clear();
                        ui.toast(format!("已批量保存 {n} 张图片")).success();
                    }
                    Err(e) => {
                        ui.toast(e).warning();
                    }
                }
            }
        }
        Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
            chat.rooms[index].selection.save_batch_pending = false;
        }
        Some(_) | None => {}
    }
}

fn save_selected_images(folder: &Path, msgs: &[Message]) -> Result<usize, &'static str> {
    let mut saved = 0usize;
    for msg in msgs {
        for (slot, pic) in msg.images.iter().enumerate() {
            let Some(bytes) = pic.bytes.as_deref() else {
                continue;
            };
            let ext = match image::guess_format(bytes) {
                Ok(image::ImageFormat::Png) => "png",
                Ok(image::ImageFormat::Gif) => "gif",
                Ok(image::ImageFormat::WebP) => "webp",
                _ => "jpg",
            };
            let mut target = folder.join(format!("ica-{}-{}.{ext}", msg.id, slot + 1));
            let mut serial = 1usize;
            while target.exists() && serial < 1000 {
                target = folder.join(format!("ica-{}-{}-{serial}.{ext}", msg.id, slot + 1));
                serial += 1;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|_| "无法写入选定文件夹，请检查权限")?;
            file.write_all(bytes)
                .and_then(|()| file.sync_all())
                .map_err(|_| "保存图片时写入失败")?;
            saved += 1;
        }
    }
    Ok(saved)
}

fn show_confirm(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.dialog.take() else {
        if ui.is_dialog_open(CONFIRM_DIALOG) {
            ui.close_dialog(CONFIRM_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(CONFIRM_DIALOG);
    }
    let count = chat.rooms[index].selection.ids.len();
    let (title, desc, confirm_label) = match dlg.kind {
        ConfirmKind::RecallSingle(_) => (
            "撤回消息？",
            "将向服务端请求撤回这条消息（若超出撤回时限可能失败）。".to_owned(),
            "确认撤回",
        ),
        ConfirmKind::DeleteSingle(_) => (
            "删除消息？",
            "将从会话记录中删除这条消息，不会撤回他人收到的消息。".to_owned(),
            "确认删除",
        ),
        ConfirmKind::RecallBatch => (
            "批量撤回所选消息？",
            format!("将依次请求撤回选中的 {count} 条消息。"),
            "批量撤回",
        ),
        ConfirmKind::DeleteBatch => (
            "批量删除所选消息？",
            format!("将删除选中的 {count} 条消息，删除后不可恢复。"),
            "批量删除",
        ),
    };
    let confirmed = ui
        .alert_dialog(CONFIRM_DIALOG, title)
        .description(desc)
        .cancel("取消")
        .confirm(confirm_label)
        .danger()
        .confirmed();

    if confirmed {
        match dlg.kind {
            ConfirmKind::RecallSingle(msg_id) => {
                super::recall_one(ui, chat, index, msg_id);
            }
            ConfirmKind::DeleteSingle(msg_id) => {
                super::execute_delete_ids(ui, chat, index, &[msg_id]);
            }
            ConfirmKind::RecallBatch => {
                let ids: Vec<u64> = chat.rooms[index]
                    .messages
                    .iter()
                    .filter(|m| {
                        !m.system && !m.hidden && chat.rooms[index].selection.ids.contains(&m.id)
                    })
                    .map(|m| m.id)
                    .collect();
                for id in ids {
                    super::recall_one(ui, chat, index, id);
                }
                chat.rooms[index].selection.ids.clear();
            }
            ConfirmKind::DeleteBatch => {
                let ids: Vec<u64> = chat.rooms[index]
                    .messages
                    .iter()
                    .filter(|m| {
                        !m.system && !m.hidden && chat.rooms[index].selection.ids.contains(&m.id)
                    })
                    .map(|m| m.id)
                    .collect();
                super::execute_delete_ids(ui, chat, index, &ids);
                chat.rooms[index].selection.ids.clear();
            }
        }
        return;
    }
    if ui.is_dialog_open(CONFIRM_DIALOG) {
        chat.rooms[index].selection.dialog = Some(dlg);
    }
}

fn show_forward(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.forward.take() else {
        if ui.is_dialog_open(FORWARD_DIALOG) {
            ui.close_dialog(FORWARD_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(FORWARD_DIALOG);
    }
    let account = chat.rooms[index].account;
    let demo = chat.bridge.is_none();
    let rooms_list: Vec<(i64, String, bool)> = chat
        .rooms
        .iter()
        .filter(|r| (demo || r.account == account) && !(r.id == 0 && r.name.is_empty()))
        .map(|r| (r.id, r.name.clone(), r.group))
        .collect();

    let mut submit = false;
    let mut close = false;
    let height = (ui.window_size().1 - 150.0).clamp(240.0, 500.0);
    ui.dialog(FORWARD_DIALOG)
        .title(format!("转发 {} 条消息", dlg.ids.len()))
        .children(|ui| {
            ui.column().w(400).h(height).gap(10).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.segmented(&mut dlg.merged)
                        .w_fill()
                        .aria_label("转发方式")
                        .children(|g| {
                            g.item(false, "逐条转发");
                            g.item(true, "合并转发");
                        });
                });
                if dlg.merged {
                    ui.checkbox(&mut dlg.hide_sender, "隐藏发送者（匿名转发）");
                }
                ui.text_input(&mut dlg.query)
                    .placeholder("搜索目标会话…")
                    .aria_label("搜索转发目标会话")
                    .clearable()
                    .w_fill();
                let needle = dlg.query.trim().to_lowercase();
                ui.scroll().fill().gap(4).children(|ui| {
                    for (rid, name, is_group) in &rooms_list {
                        if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                            continue;
                        }
                        let mut checked = dlg.targets.contains(rid);
                        let tag = if *is_group { "[群] " } else { "" };
                        if ui.checkbox(&mut checked, format!("{tag}{name}")).changed() {
                            if checked {
                                dlg.targets.insert(*rid);
                            } else {
                                dlg.targets.remove(rid);
                            }
                        }
                    }
                });
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(format!("已选 {} 个目标", dlg.targets.len()))
                        .text_sm()
                        .muted();
                    ui.spacer();
                    if ui.button("取消").ghost().clicked() {
                        close = true;
                    }
                    if ui
                        .button("确认转发")
                        .primary()
                        .disabled(dlg.targets.is_empty())
                        .clicked()
                    {
                        submit = true;
                    }
                });
            });
        });

    if submit {
        execute_forward(ui, chat, index, &dlg);
        chat.rooms[index].selection.ids.clear();
        ui.close_dialog(FORWARD_DIALOG);
        return;
    }
    if close || !ui.is_dialog_open(FORWARD_DIALOG) {
        ui.close_dialog(FORWARD_DIALOG);
        return;
    }
    chat.rooms[index].selection.forward = Some(dlg);
}

fn execute_forward(ui: &mut Ui<'_>, chat: &mut Chat, source_index: usize, dlg: &ForwardDialog) {
    let source_remote = chat.rooms[source_index].remote_id;
    let source_group = chat.rooms[source_index].group;
    let messages: Vec<Message> = chat.rooms[source_index]
        .messages
        .iter()
        .filter(|m| !m.system && !m.hidden && dlg.ids.contains(&m.id))
        .cloned()
        .collect();
    if messages.is_empty() {
        ui.toast("所选消息已不可用").warning();
        return;
    }
    let targets: Vec<usize> = chat
        .rooms
        .iter()
        .enumerate()
        .filter(|(_, r)| dlg.targets.contains(&r.id))
        .map(|(i, _)| i)
        .collect();
    if targets.is_empty() {
        return;
    }

    if !dlg.merged {
        let mut sent = 0usize;
        let online = chat.bridge.is_some();
        for &target_idx in &targets {
            for msg in &messages {
                if online && let Some(raw) = &msg.raw_msg {
                    let target_remote = chat.rooms[target_idx].remote_id;
                    let account_uid = chat.account_uid(chat.rooms[target_idx].account);
                    let content = match raw {
                        Value::Array(_) => raw.clone(),
                        Value::Object(_) => json!([raw]),
                        _ => continue,
                    };
                    if chat.send_command(
                        account_uid,
                        IcaCommand::SendRawMessage {
                            room_id: target_remote,
                            content,
                        },
                    ) {
                        sent += 1;
                    }
                } else {
                    let mut cloned = msg.clone();
                    cloned.id = 0;
                    cloned.remote_id.clear();
                    cloned.quote = None;
                    cloned.quote_id = None;
                    if chat.send_at(target_idx, cloned) {
                        sent += 1;
                    }
                }
            }
        }
        ui.toast(format!("已逐条转发 {sent} 条消息")).success();
        return;
    }

    if chat.bridge.is_some() {
        let nodes: Vec<Value> = messages
            .iter()
            .map(|m| build_forward_node(m, dlg.hide_sender))
            .collect();
        let origin = source_group.then(|| source_remote.abs());
        let mut sent_targets = 0usize;
        for &target_idx in &targets {
            let target_remote = chat.rooms[target_idx].remote_id;
            let account_uid = chat.account_uid(chat.rooms[target_idx].account);
            if chat.send_command(
                account_uid,
                IcaCommand::SendMergedForward {
                    nodes: nodes.clone(),
                    direct_message: target_remote > 0,
                    origin,
                    target_room_id: target_remote,
                },
            ) {
                sent_targets += 1;
            }
        }
        ui.toast(format!("已向 {sent_targets} 个会话提交合并转发"))
            .success();
    } else {
        let mut preview_lines = Vec::new();
        let mut wire_rows = Vec::new();
        for m in &messages {
            let author = if dlg.hide_sender {
                "匿名成员"
            } else {
                m.author.as_str()
            };
            let body = if m.text.trim().is_empty() {
                m.file.as_deref().unwrap_or("[媒体消息]")
            } else {
                m.text.as_str()
            };
            preview_lines.push(format!(
                "{author}: {}",
                body.chars().take(40).collect::<String>()
            ));
            wire_rows.push(json!({
                "_id": format!("fwd-{}", m.id),
                "senderId": if dlg.hide_sender { 10000 } else { m.sender_id },
                "username": author,
                "content": body,
                "time": m.timestamp_ms,
                "files": [],
            }));
        }
        let wire = WireMessage {
            msg_id: "local-forward".into(),
            sender_id: 10001,
            sender_name: "我".into(),
            content: "[Forward: local-demo]".into(),
            code: Value::Array(wire_rows),
            time: Local::now().to_utc(),
            time_text: Local::now().format("%H:%M:%S").to_string(),
            date_text: Local::now().format("%Y/%m/%d").to_string(),
            role: "member".into(),
            files: vec![],
            reply: None,
            at: crate::ica::types::message::At::None,
            deleted: false,
            system: false,
            mirai: Value::Null,
            reveal: false,
            flash: false,
            title: String::new(),
            anonymous_id: None,
            hide: false,
            bubble_id: 1,
            subid: 1,
            head_img: Value::Null,
            raw_msg: None,
        };
        let card = crate::forward::parse(&wire);
        for &target_idx in &targets {
            let msg = Message {
                text: "[合并转发]".into(),
                forward: card.clone(),
                ..Default::default()
            };
            chat.send_at(target_idx, msg);
        }
        ui.toast(format!("已向 {} 个会话发送合并转发", targets.len()))
            .success();
    }
}

pub fn build_forward_node(msg: &Message, hide_sender: bool) -> Value {
    let nickname = if hide_sender {
        "匿名成员"
    } else {
        msg.reply_author.as_deref().unwrap_or(&msg.author)
    };
    let user_id = if hide_sender || msg.sender_id <= 0 {
        10000
    } else {
        msg.sender_id
    };
    let message_elements = if let Some(raw) = &msg.raw_msg {
        match raw {
            Value::Array(items) if !items.is_empty() => Value::Array(items.clone()),
            Value::Object(map) if map.contains_key("type") => json!([raw]),
            _ => json!([{"type": "text", "data": {"text": msg.text}}]),
        }
    } else if !msg.text.is_empty() {
        json!([{"type": "text", "data": {"text": msg.text}}])
    } else {
        json!([{"type": "text", "data": {"text": msg.file.as_deref().unwrap_or("[消息]")}}])
    };
    json!({
        "user_id": user_id,
        "nickname": nickname,
        "message": message_elements,
        "time": msg.timestamp_ms / 1000,
        "id": msg.remote_id,
        "consistent": true,
    })
}

fn show_raw_card(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.raw_card.take() else {
        if ui.is_dialog_open(RAW_CARD_DIALOG) {
            ui.close_dialog(RAW_CARD_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(RAW_CARD_DIALOG);
    }
    let mut submit = false;
    let mut close = false;
    ui.dialog(RAW_CARD_DIALOG)
        .title("发送 JSON / XML 结构化卡片")
        .children(|ui| {
            ui.column().w(440).gap(10).children(|ui| {
                ui.segmented(&mut dlg.kind)
                    .w_fill()
                    .aria_label("卡片格式")
                    .children(|g| {
                        g.item(RawCardKind::Json, "JSON 卡片");
                        g.item(RawCardKind::Xml, "XML 卡片");
                    });
                let area = ui
                    .textarea(&mut dlg.content)
                    .placeholder(match dlg.kind {
                        RawCardKind::Json => r#"{"app":"com.tencent.structmsg","prompt":"[卡片]","meta":{"detail":{"title":"标题","desc":"内容"}}}"#,
                        RawCardKind::Xml => r#"<msg serviceID="1"><item><title>标题</title><summary>内容</summary></item></msg>"#,
                    })
                    .aria_label("卡片源码输入")
                    .w_fill()
                    .h(180)
                    .response();
                if area.changed() {
                    dlg.error = None;
                }
                if let Some(err) = dlg.error {
                    let danger = ui.theme().danger;
                    ui.text(err).text_sm().text_color(danger);
                }
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.spacer();
                    if ui.button("取消").ghost().clicked() {
                        close = true;
                    }
                    if ui.button("发送卡片").primary().icon(IconName::Send).clicked() {
                        submit = true;
                    }
                });
            });
        });

    if submit {
        let trimmed = dlg.content.trim();
        if trimmed.is_empty() {
            dlg.error = Some("请输入卡片内容");
        } else {
            let valid = match dlg.kind {
                RawCardKind::Json => serde_json::from_str::<Value>(trimmed)
                    .map(|_| ())
                    .map_err(|_| "JSON 格式无效，请检查括号与引号"),
                RawCardKind::Xml => roxmltree::Document::parse(trimmed)
                    .map(|_| ())
                    .map_err(|_| "XML 格式无效，请检查标签闭合"),
            };
            match valid {
                Ok(()) => {
                    let kind_str = match dlg.kind {
                        RawCardKind::Json => "json",
                        RawCardKind::Xml => "xml",
                    };
                    if chat.bridge.is_some() {
                        let remote_id = chat.rooms[index].remote_id;
                        let account_uid = chat.account_uid(chat.rooms[index].account);
                        let raw = json!([{"type": kind_str, "data": {"data": trimmed}}]);
                        if chat.send_command(
                            account_uid,
                            IcaCommand::SendRawMessage {
                                room_id: remote_id,
                                content: raw,
                            },
                        ) {
                            ui.toast("已提交结构化卡片").success();
                            ui.close_dialog(RAW_CARD_DIALOG);
                            return;
                        }
                        dlg.error = Some("发送失败，请检查 Bridge 连接");
                    } else {
                        let msg = Message {
                            text: format!("[{} 卡片]", kind_str.to_uppercase()),
                            code: Some(Value::String(trimmed.to_owned())),
                            ..Default::default()
                        };
                        chat.send_at(index, msg);
                        ui.toast("已发送本地演示卡片").success();
                        ui.close_dialog(RAW_CARD_DIALOG);
                        return;
                    }
                }
                Err(err) => dlg.error = Some(err),
            }
        }
    }
    if close || !ui.is_dialog_open(RAW_CARD_DIALOG) {
        ui.close_dialog(RAW_CARD_DIALOG);
        return;
    }
    chat.rooms[index].selection.raw_card = Some(dlg);
}

fn show_source(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.source.take() else {
        if ui.is_dialog_open(SOURCE_DIALOG) {
            ui.close_dialog(SOURCE_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(SOURCE_DIALOG);
    }
    let mut close = false;
    ui.dialog(SOURCE_DIALOG).title(&dlg.title).children(|ui| {
        ui.column().w(460).h(360).gap(10).children(|ui| {
            ui.scroll().fill().children(|ui| {
                ui.text(&dlg.body).text_sm().selectable();
            });
            ui.row().w_fill().gap(8).children(|ui| {
                if ui
                    .button("复制源码")
                    .outline()
                    .icon(IconName::Copy)
                    .clicked()
                {
                    ui.copy_text(&dlg.body);
                    ui.toast("已复制源码");
                }
                ui.spacer();
                if ui.button("关闭").primary().clicked() {
                    close = true;
                }
            });
        });
    });
    if close || !ui.is_dialog_open(SOURCE_DIALOG) {
        ui.close_dialog(SOURCE_DIALOG);
        return;
    }
    chat.rooms[index].selection.source = Some(dlg);
}

fn show_reaction(ui: &mut Ui<'_>, chat: &mut Chat, index: usize) {
    let Some(mut dlg) = chat.rooms[index].selection.reaction.take() else {
        if ui.is_dialog_open(REACTION_DIALOG) {
            ui.close_dialog(REACTION_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut dlg.opening) {
        ui.open_dialog(REACTION_DIALOG);
    }
    let mut picked: Option<(&str, u8)> = None;
    let mut close = false;
    ui.dialog(REACTION_DIALOG)
        .title("选择表情回应")
        .children(|ui| {
            ui.column().w(340).gap(10).children(|ui| {
                ui.flow().w_fill().gap(6).children(|ui| {
                    for &(id, kind, emoji, tip) in QUICK_REACTIONS {
                        if ui.button(emoji).outline().tooltip(tip).clicked() {
                            picked = Some((id, kind));
                        }
                    }
                });
                ui.row().w_fill().children(|ui| {
                    ui.spacer();
                    if ui.button("取消").ghost().clicked() {
                        close = true;
                    }
                });
            });
        });
    if let Some((id, kind)) = picked {
        super::toggle_reaction(ui, chat, index, dlg.local_id, id, kind);
        ui.close_dialog(REACTION_DIALOG);
        return;
    }
    if close || !ui.is_dialog_open(REACTION_DIALOG) {
        ui.close_dialog(REACTION_DIALOG);
        return;
    }
    chat.rooms[index].selection.reaction = Some(dlg);
}
