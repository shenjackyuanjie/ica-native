//! 视频卡片预览与本地打开。

use std::path::Path;

use cpui::{FileDialog, IconName, Ui};
use serde_json::json;

use crate::ica::{IcaCommand, types::files::MessageFile};
use crate::media::transfers::{VIDEO_DIALOG, VideoPreview, queue::start_download};
use crate::model::Chat;

/// 点击聊天视频：默认先打开预览；保存的偏好要求直接用系统播放器时，走现有下载队列并
/// 在成功后交给系统默认程序打开。失败按下载队列原有提示，不写入或改动视频预览缓存。
pub fn play_video(ui: &mut Ui<'_>, chat: &mut Chat, index: usize, msg_id: u64, file: MessageFile) {
    if chat.preferences.committed_reading().system_video_player {
        start_download(ui, chat, index, &file, None, true);
        return;
    }
    open_video(chat, index, msg_id, file);
}

pub fn open_video(chat: &mut Chat, index: usize, msg_id: u64, file: MessageFile) {
    let Some(room) = chat.rooms.get(index) else {
        return;
    };
    let remote_msg_id = room
        .messages
        .iter()
        .find(|m| m.id == msg_id)
        .map_or_default(|m| m.remote_id.clone());
    chat.transfers.video = Some(VideoPreview {
        account: room.account,
        room_id: room.id,
        remote_room: room.remote_id,
        remote_msg_id,
        file,
        opening: true,
    });
}

pub fn show_video_dialog(ui: &mut Ui<'_>, chat: &mut Chat) {
    let Some(mut video) = chat.transfers.video.take() else {
        if ui.is_dialog_open(VIDEO_DIALOG) {
            ui.close_dialog(VIDEO_DIALOG);
        }
        return;
    };
    if std::mem::take(&mut video.opening) {
        ui.open_dialog(VIDEO_DIALOG);
    }
    let mut close = false;
    let mut download_open = false;
    let mut save_as = false;
    let mut refresh_url = false;
    let name = video.file.name.as_deref().unwrap_or("视频附件").to_owned();
    let size_text = video.file.size.filter(|&s| s > 0).map_or_else(
        || "未知大小".into(),
        |s| format!("{:.2} MiB", s as f64 / (1024.0 * 1024.0)),
    );

    let accent = ui.theme().accent;
    ui.dialog(VIDEO_DIALOG)
        .title(format!("视频预览 · {name}"))
        .children(|ui| {
            ui.column().w(420).gap(10).children(|ui| {
                ui.row().gap(8).items_center().children(|ui| {
                    ui.icon(IconName::Video).size(24).text_color(accent);
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.text(&name).font_semibold().truncate();
                        ui.text(format!("大小：{size_text}")).text_sm().muted();
                    });
                });
                if video.file.url.is_empty() {
                    ui.text("暂无直链，可尝试刷新地址").text_sm().muted();
                } else {
                    ui.text(&video.file.url)
                        .text_sm()
                        .muted()
                        .line_clamp(3)
                        .selectable();
                }
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    if ui.button("下载并打开").primary().small().clicked() {
                        download_open = true;
                    }
                    if ui.button("另存为").outline().small().clicked() {
                        save_as = true;
                    }
                    if !video.file.url.is_empty()
                        && ui.button("复制链接").outline().small().clicked()
                    {
                        ui.copy_text(&video.file.url);
                        ui.toast("已复制视频地址");
                    }
                    if chat.bridge.is_some()
                        && !video.remote_msg_id.is_empty()
                        && ui.button("刷新地址").outline().small().clicked()
                    {
                        refresh_url = true;
                    }
                    ui.spacer();
                    if ui.button("关闭").ghost().small().clicked() {
                        close = true;
                    }
                });
            });
        });

    let room_idx = chat
        .rooms
        .iter()
        .position(|r| r.account == video.account && r.id == video.room_id);
    if download_open && let Some(idx) = room_idx {
        start_download(ui, chat, idx, &video.file, None, true);
    }
    if save_as && room_idx.is_some() {
        chat.transfers.pending_save_as = Some((video.account, video.room_id, video.file.clone()));
        ui.show_file_dialog(
            ("transfer-save-as", video.room_id),
            FileDialog::open_folder().title("选择保存视频的文件夹"),
        );
    }
    if refresh_url && let Some(idx) = room_idx {
        let uid = chat.account_uid(video.account);
        let _ = chat.send_command(
            uid,
            IcaCommand::RenewMessage {
                room_id: video.remote_room,
                message_id: video.remote_msg_id.clone(),
            },
        );
        let _ = chat.send_command(
            uid,
            IcaCommand::SocketApiCall {
                event: "getMsgNewURL".into(),
                args: vec![json!(video.remote_msg_id)],
                expect_ack: true,
            },
        );
        let _ = idx;
        ui.toast("已请求刷新视频地址");
    }

    if close || !ui.is_dialog_open(VIDEO_DIALOG) {
        ui.close_dialog(VIDEO_DIALOG);
        return;
    }
    chat.transfers.video = Some(video);
}

pub fn open_path_externally(path: &Path) {
    let app = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(app).arg(path).spawn();
}
