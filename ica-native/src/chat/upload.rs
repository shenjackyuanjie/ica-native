//! 普通聊天附件的 Bridge 上传反馈；状态只保留在当前连接，不写入草稿、历史库或配置。

#[cfg(test)]
mod tests;

use crate::app::windows;
use crate::ica::BridgeEvent;
use crate::model::Chat;
use cpui::{Ui, Window};
use serde_json::Value;
use std::collections::HashMap;

const DIALOG: &str = "chat-file-upload-progress";

#[derive(Default)]
pub struct Uploads {
    // 发送队列按连接串行；同一协议房间号在不同账号可以同时传输。
    active: HashMap<(usize, i64), Progress>,
    serial: u64,
}

struct Progress {
    serial: u64,
    file_name: String,
    uploaded: Option<u64>,
    total: u64,
}

impl Uploads {
    /// 从本地上传任务接收进度和提交结果，失败不自动重发。
    pub fn event(&mut self, account: usize, event: &BridgeEvent) {
        let data = event.payload().get(0).unwrap_or(event.payload());
        let Some(room) = data["roomId"].as_i64().filter(|&room| room != 0) else {
            return;
        };
        let key = (account, room);
        match event.name() {
            "fileUploadProgress" => {
                let Some(total) = data["total"].as_u64().filter(|&total| total > 0) else {
                    return;
                };
                match data.get("uploaded") {
                    Some(Value::Null) => {
                        self.serial = self.serial.wrapping_add(1);
                        self.active.insert(
                            key,
                            Progress {
                                serial: self.serial,
                                file_name: data["fileName"]
                                    .as_str()
                                    .filter(|name| !name.is_empty() && name.len() <= 220)
                                    .unwrap_or("附件")
                                    .to_owned(),
                                uploaded: None,
                                total,
                            },
                        );
                    }
                    Some(value) => {
                        if let (Some(progress), Some(uploaded)) =
                            (self.active.get_mut(&key), value.as_u64())
                            && progress.total == total
                            && uploaded <= total
                            && uploaded >= progress.uploaded.unwrap_or_default()
                        {
                            progress.uploaded = Some(uploaded);
                        }
                    }
                    None => {}
                }
            }
            "fileUploadCompleted" => {
                self.active.remove(&key);
            }
            "commandFailed"
                if data["kind"] == "sendFileMessage"
                    && matches!(
                        data["status"].as_str(),
                        Some("uploadFailed" | "submissionUnknown")
                    ) =>
            {
                // 排队失败没有上传状态，不能关掉同一房间里已在上传的另一条消息。
                self.active.remove(&key);
            }
            _ => {}
        }
    }

    /// 断线时上传任务被中止，只清理该连接的进度。
    pub fn reset(&mut self, account: usize) {
        self.active.retain(|&(owner, _), _| owner != account);
    }
}

fn bytes(size: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * KIB;
    if size >= MIB {
        format!("{:.2} MiB", size as f64 / MIB as f64)
    } else if size >= KIB {
        format!("{:.1} KiB", size as f64 / KIB as f64)
    } else {
        format!("{size} B")
    }
}

/// 在附件所属会话窗口显示弹窗，独立聊天已打开时不在主窗重复显示。
pub fn show(ui: &mut Ui<'_>, chat: &Chat) {
    let progress = windows::index(chat, ui.window())
        .and_then(|index| chat.rooms.get(index))
        .filter(|room| ui.window() != Window::MAIN || !windows::is_open(ui, room.id))
        .and_then(|room| {
            chat.file_uploads
                .active
                .get(&(room.account, room.remote_id))
        });
    let serial = progress.map(|progress| progress.serial);
    let changed = ui.local_mut(
        (DIALOG, "visible"),
        || None,
        |previous| std::mem::replace(previous, serial) != serial,
    );
    let Some(progress) = progress else {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    };
    if changed {
        ui.open_dialog(DIALOG);
    }
    let hide = ui.dialog(DIALOG).title("上传文件到 Bridge").children(|ui| {
        ui.column().w_fill().gap(10).children(|ui| {
            ui.text(&progress.file_name)
                .font_semibold()
                .truncate()
                .w_fill();
            if let Some(uploaded) = progress.uploaded {
                let ratio = uploaded as f64 / progress.total as f64;
                ui.progress(ratio).w_fill();
                ui.text(format!(
                    "{}% · {} / {}",
                    (ratio * 100.0) as u64,
                    bytes(uploaded),
                    bytes(progress.total)
                ))
                .text_sm()
                .muted();
                if uploaded == progress.total {
                    ui.text("文件已上传到 Bridge，正在提交消息…")
                        .text_sm()
                        .muted();
                }
            } else {
                ui.row().items_center().gap(8).children(|ui| {
                    ui.spinner();
                    ui.text(format!("正在准备文件… · {}", bytes(progress.total)))
                        .text_sm();
                });
            }
            ui.row()
                .w_fill()
                .justify_end()
                .children(|ui| ui.button("在后台继续").small().outline().clicked())
        })
    });
    if hide == Some(true) {
        ui.close_dialog(DIALOG);
    }
}
