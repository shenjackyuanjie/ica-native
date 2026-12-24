//! 普通聊天附件的 Bridge 上传反馈。
//!
//! 文件内容由 `ica-core` 以分片流式上传；这里仅接收脱敏的字节计数并绘制轻量进度弹窗。
//! 进度属于运行态，不写入草稿、历史库或配置，失败时由 `commandFailed` 统一清除。

use crate::ica::BridgeEvent;
use crate::model::{Chat, FileUploadProgress};
use cpui::Ui;
use std::time::Duration;

const DIALOG: &str = "chat-file-upload-progress";

/// 消费 Bridge 的文件上传事件；完成帧不保留状态，避免发送成功后弹窗悬挂。
pub fn event(chat: &mut Chat, event: &BridgeEvent) {
    let data = event.payload().get(0).unwrap_or(event.payload());
    match event.name() {
        "fileUploadProgress" => {
            let Some(room_id) = data["roomId"].as_i64() else {
                return;
            };
            let Some(total) = data["total"].as_u64().filter(|&total| total > 0) else {
                return;
            };
            let uploaded = data["uploaded"].as_u64().unwrap_or_default().min(total);
            if uploaded >= total {
                chat.file_upload = None;
            } else {
                chat.file_upload = Some(FileUploadProgress {
                    room_id,
                    file_name: data["fileName"]
                        .as_str()
                        .filter(|name| !name.is_empty() && name.len() <= 220)
                        .unwrap_or("附件")
                        .to_owned(),
                    uploaded,
                    total,
                });
            }
        }
        "commandFailed" if data["kind"].as_str() == Some("sendFileMessage") => {
            chat.file_upload = None;
        }
        _ => {}
    }
}

/// 在主窗绘制 Bridge 分片上传进度；没有活动任务时不占用界面。
pub fn show(ui: &mut Ui<'_>, chat: &Chat) {
    let Some(progress) = &chat.file_upload else {
        return;
    };
    ui.request_repaint_after(Duration::from_millis(120));
    let ratio = progress.uploaded as f64 / progress.total as f64;
    ui.dialog(DIALOG).title("正在上传文件").children(|ui| {
        ui.column().w(420).gap(10).children(|ui| {
            ui.text(&progress.file_name)
                .font_semibold()
                .truncate()
                .w_fill();
            ui.progress(ratio).w_fill();
            ui.text(format!(
                "{} / {} MiB · 会话 {}",
                progress.uploaded.div_ceil(1024 * 1024),
                progress.total.div_ceil(1024 * 1024),
                progress.room_id
            ))
            .text_sm()
            .muted();
            ui.text("文件将通过 Bridge 分片上传，上传完成后才会发送消息。")
                .text_sm()
                .muted();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::event;
    use crate::{ica::BridgeEvent, model::Chat};
    use serde_json::json;

    #[test]
    fn progress_frame_is_scoped_and_completion_clears_the_popup() {
        let mut chat = Chat::default();
        event(
            &mut chat,
            &BridgeEvent::from_protocol(
                "1",
                "fileUploadProgress",
                json!({"roomId": 7, "fileName": "large.bin", "uploaded": 5, "total": 10}),
            ),
        );
        let progress = chat.file_upload.as_ref().expect("未完成上传应显示进度");
        assert_eq!(progress.room_id, 7);
        assert_eq!(progress.uploaded, 5);
        assert_eq!(progress.total, 10);

        event(
            &mut chat,
            &BridgeEvent::from_protocol(
                "1",
                "fileUploadProgress",
                json!({"roomId": 7, "fileName": "large.bin", "uploaded": 10, "total": 10}),
            ),
        );
        assert!(chat.file_upload.is_none(), "完成帧应收起进度弹窗");
    }
}
