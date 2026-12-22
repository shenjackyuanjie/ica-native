//! Socket.IO 状态与高级 Socket API 面板。
//!
//! 状态只读取桥接层公开信息，事件日志由 `Bridge` 记录；高级调用只组装
//! `IcaCommand::SocketApiCall`，不直接持有 socket 客户端。

mod summary;
#[cfg(test)]
mod tests;

use cpui::Ui;
use serde_json::Value;

use crate::ica::IcaCommand;
use crate::model::Chat;

pub use summary::{payload_count, summarize_event};

const DIALOG: &str = "socket-io-status";

/// 面板的打开状态与高级调用输入。
pub struct SocketUi {
    open: bool,
    opening: bool,
    event: String,
    args: String,
    expect_ack: bool,
    error: Option<String>,
    notice: Option<String>,
}

impl Default for SocketUi {
    fn default() -> Self {
        Self {
            open: false,
            opening: false,
            event: String::new(),
            args: "[]".into(),
            expect_ack: true,
            error: None,
            notice: None,
        }
    }
}

impl SocketUi {
    pub fn open(&mut self) {
        self.open = true;
        self.opening = true;
        self.error = None;
        self.notice = None;
        if self.args.trim().is_empty() {
            self.args = "[]".into();
        }
    }
}

/// 解析高级调用输入；事件名不能为空，参数必须是 JSON 数组。
pub fn parse_call(event: &str, args: &str) -> Result<(String, Vec<Value>), String> {
    let event = event.trim();
    if event.is_empty() {
        return Err("事件名不能为空".into());
    }
    let value: Value =
        serde_json::from_str(args.trim()).map_err(|error| format!("参数不是合法 JSON：{error}"))?;
    let Value::Array(args) = value else {
        return Err("参数必须是 JSON 数组".into());
    };
    Ok((event.to_owned(), args))
}

/// 只展示 scheme + host + port；userinfo、path、query、fragment 一律丢弃。
pub fn display_origin(address: Option<&str>) -> String {
    let Some(address) = address else {
        return "未连接".into();
    };
    let Ok(url) = reqwest::Url::parse(address) else {
        return "已连接".into();
    };
    let origin = url.origin().ascii_serialization();
    if origin.is_empty() || origin == "null" {
        "已连接".into()
    } else {
        origin
    }
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat, state: &mut SocketUi) {
    if std::mem::take(&mut state.opening) {
        ui.open_dialog(DIALOG);
    }
    if !state.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    }
    let height = (ui.window_size().1 - 190.0).clamp(420.0, 680.0);
    let mut send = false;
    let mut close = false;
    ui.dialog(DIALOG).title("Socket.IO 状态").children(|ui| {
        ui.column().w(640).h(height).gap(8).children(|ui| {
            status(ui, chat);
            ui.separator();
            advanced(ui, state, &mut send);
            if let Some(error) = &state.error {
                let danger = ui.theme().danger;
                ui.text(error).text_color(danger).text_sm();
            }
            if let Some(notice) = &state.notice {
                ui.text(notice).text_sm();
            }
            ui.row().w_fill().children(|ui| {
                ui.spacer();
                if ui.button("关闭").ghost().clicked() {
                    close = true;
                }
            });
        });
    });
    if send {
        send_call(ui, chat, state);
    }
    if close || !ui.is_dialog_open(DIALOG) {
        state.open = false;
        state.opening = false;
        ui.close_dialog(DIALOG);
    }
}

fn status(ui: &mut Ui<'_>, chat: &Chat) {
    let account = current_account(chat);
    let bridge = chat.bridge.as_ref();
    let address = display_origin(bridge.and_then(|bridge| bridge.address(account)));
    let protocol = bridge
        .and_then(|bridge| bridge.protocol_version(account))
        .unwrap_or("未上报");
    let version = bridge
        .and_then(|bridge| bridge.bridge_version(account))
        .unwrap_or("未上报");
    let identity = bridge
        .and_then(|bridge| bridge.account_uid(account))
        .map_or_else(|| "未确认".to_owned(), |uin| format!("QQ {uin}"));
    let label = bridge.map_or_else(String::new, |bridge| bridge.account_label(account));
    let room = chat.main_room_index().map_or_else(
        || "无".to_owned(),
        |index| {
            let room = &chat.rooms[index];
            format!("{} ({})", room.name, room.remote_id)
        },
    );
    ui.text(format!("连接地址：{address}")).text_sm();
    ui.text(format!("账号：{label} · 身份：{identity}"))
        .text_sm();
    ui.text(format!(
        "连接：{}",
        bridge.map_or("未连接", |bridge| bridge.connection(account))
    ))
    .text_sm();
    ui.text(format!("Bridge：{version} · 协议：{protocol}"))
        .text_sm();
    ui.text(format!("当前房间：{room}")).text_sm();

    let recent = bridge.map_or_else(Vec::new, |bridge| bridge.recent_events(account));
    ui.text(format!("最近事件（{} 条）", recent.len()))
        .font_medium();
    if recent.is_empty() {
        ui.text("还没有收到或发出 Socket 事件。").muted().text_sm();
    } else {
        ui.scroll().w_fill().h(150).children(|ui| {
            for record in recent.iter().rev().take(24) {
                let direction = if record.incoming { "收" } else { "发" };
                ui.text(format!(
                    "{} [{direction}·{}] {}",
                    record.at, record.account, record.summary
                ))
                .text_sm()
                .truncate();
            }
        });
    }
    if let Some(record) = recent.iter().rev().find(|record| {
        record.incoming && matches!(record.event.as_str(), "socketApiResponse" | "commandFailed")
    }) {
        ui.text(format!("最近回执：{}", record.summary))
            .text_sm()
            .truncate();
    }
}

fn advanced(ui: &mut Ui<'_>, state: &mut SocketUi, send: &mut bool) {
    ui.text("高级 Socket API").font_medium();
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        ui.text("事件名").w(52);
        ui.text_input(&mut state.event)
            .placeholder("例如 getGroupMembers")
            .aria_label("Socket API 事件名")
            .w_fill();
    });
    ui.text("JSON 参数数组").text_sm().muted();
    let height = (ui.window_size().1 - 520.0).clamp(90.0, 180.0);
    ui.textarea(&mut state.args)
        .aria_label("Socket API JSON 参数")
        .placeholder("[123456]")
        .w_fill()
        .h(height);
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        ui.checkbox(&mut state.expect_ack, "等待 ack");
        ui.spacer();
        if ui.button("发送").primary().clicked() {
            *send = true;
        }
    });
}

fn send_call(ui: &mut Ui<'_>, chat: &mut Chat, state: &mut SocketUi) {
    let account = current_account(chat);
    match parse_call(&state.event, &state.args) {
        Err(error) => {
            state.error = Some(error);
            state.notice = None;
        }
        Ok((event, args)) => {
            let payload = Value::Array(args.clone());
            if let Some(bridge) = chat.bridge.as_ref() {
                bridge.record_outgoing_event(account, &event, &payload);
            }
            let command = IcaCommand::SocketApiCall {
                event: event.clone(),
                args,
                expect_ack: state.expect_ack,
            };
            match chat.dispatch_account(account, command) {
                Ok(()) => {
                    state.error = None;
                    state.notice = Some(if state.expect_ack {
                        format!("已发送 {event}，等待回执。")
                    } else {
                        format!("已发送 {event}（未等待回执）。")
                    });
                }
                Err(error) => {
                    state.error = Some(error.to_owned());
                    state.notice = None;
                }
            }
        }
    }
    ui.request_repaint();
}

fn current_account(chat: &Chat) -> usize {
    chat.rooms.get(chat.selected).map_or(0, |room| room.account)
}
