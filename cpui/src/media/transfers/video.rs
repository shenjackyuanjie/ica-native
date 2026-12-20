//! 视频卡片预览、浏览器直链播放与本地打开。

use std::path::Path;

use cpui::{FileDialog, IconName, Ui};
use serde_json::json;

use crate::chat::history::{launch_browser, web_link_target};
use crate::ica::{IcaCommand, types::files::MessageFile};
use crate::media::transfers::{VIDEO_DIALOG, VideoPreview, browser_player, queue::start_download};
use crate::model::Chat;

/// 只接收明确的网页直链；不把 Bridge 文件 ID 或相对路径补成域名。
pub fn video_link(raw: &str) -> Option<reqwest::Url> {
    let (scheme, _) = raw.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    web_link_target(raw)
}

pub fn play_video_link(ui: &mut Ui<'_>, url: &reqwest::Url) {
    let scheme = url.scheme();
    tracing::info!(scheme, "请求在浏览器播放视频");
    let page = match browser_player::start(url) {
        Ok(page) => page,
        Err(error) => {
            tracing::warn!(scheme, error_kind = ?error.kind(), os_code = ?error.raw_os_error(), "无法启动本机视频播放页");
            ui.toast("无法启动本机视频播放页，请稍后重试").warning();
            return;
        }
    };
    match launch_browser(&page) {
        Ok(()) => tracing::info!(scheme, "已向系统提交视频播放页，不代表播放成功"),
        Err(error) => {
            tracing::warn!(
                scheme,
                error_kind = ?error.kind(),
                os_code = ?error.raw_os_error(),
                "向系统提交视频播放页失败"
            );
            ui.toast("无法启动浏览器，请复制链接或下载后播放").warning();
        }
    }
}

/// 点击「详情/播放」：默认先打开预览；偏好要求使用系统播放器时，走现有下载队列并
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
        refresh_request: None,
        refresh_generation: 0,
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
                ui.flow().w_fill().gap(6).children(|ui| {
                    if let Some(url) = video_link(&video.file.url)
                        && ui
                            .button("浏览器播放")
                            .icon(IconName::Play)
                            .primary()
                            .small()
                            .clicked()
                    {
                        play_video_link(ui, &url);
                    }
                    if ui.button("下载并打开").outline().small().clicked() {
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
                    let refreshing = video.refresh_request.is_some();
                    if chat.bridge.is_some()
                        && !video.remote_msg_id.is_empty()
                        && ui
                            .button(if refreshing {
                                "刷新中…"
                            } else {
                                "刷新地址"
                            })
                            .outline()
                            .small()
                            .disabled(refreshing)
                            .clicked()
                    {
                        refresh_url = true;
                    }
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
        let target_matches = chat.rooms.get(idx).is_some_and(|room| {
            room.account == video.account
                && room.id == video.room_id
                && room.remote_id == video.remote_room
        });
        let generation = chat
            .bridge
            .as_ref()
            .map_or(0, |bridge| bridge.generation(video.account));
        let request_id = {
            let seq = &mut chat.transfers.next_request;
            *seq = seq.wrapping_add(1).max(1);
            *seq
        };
        let message_id = video.remote_msg_id.clone();
        let sent = target_matches
            && chat
                .dispatch(idx, move |_| IcaCommand::SocketApiCallTracked {
                    event: "getMsgNewURL".into(),
                    args: vec![json!(message_id)],
                    expect_ack: true,
                    request_id,
                })
                .is_ok();
        if sent {
            video.refresh_request = Some(request_id);
            video.refresh_generation = generation;
            tracing::info!(request_id, "已请求 Bridge 刷新视频地址");
            ui.toast("已请求刷新视频地址");
        } else {
            tracing::warn!(request_id, target_matches, "视频地址刷新请求未发送");
            ui.toast("刷新视频地址请求发送失败").warning();
        }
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
    match std::process::Command::new(app).arg(path).spawn() {
        Ok(mut child) => {
            tracing::info!(launcher = app, "已请求系统打开本地文件或目录");
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(error) => tracing::warn!(
            launcher = app,
            error_kind = ?error.kind(),
            os_code = ?error.raw_os_error(),
            "请求系统打开本地文件或目录失败"
        ),
    }
}
