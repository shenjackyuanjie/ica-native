//! 传输管理窗口与文件选择对话框。

use std::sync::atomic::Ordering;

use cpui::{FileDialog, FileDialogOutcome, IconName, Shortcut, Ui};

use crate::app::windows;
use crate::ica::types::files::MessageFile;
use crate::media::transfers::{
    DIALOG, JobStatus, TransferJob, Transfers, default_download_dir, ensure_rules_loaded,
    queue::start_chat_download,
    rules::{set_room_download_path, toggle_room_auto_download},
    video::{open_path_externally, show_video_dialog},
};
use crate::model::Chat;

pub const FLASH_DIALOG: &str = "ica-flash-downloads";

pub struct SaveAs {
    account: usize,
    room: i64,
    file: MessageFile,
}

pub fn choose_save_folder(
    ui: &mut Ui<'_>,
    chat: &mut Chat,
    index: usize,
    file: MessageFile,
    title: &str,
) {
    let room = &chat.rooms[index];
    chat.transfers.pending_save_as.insert(
        ui.window(),
        SaveAs {
            account: room.account,
            room: room.id,
            file,
        },
    );
    ui.show_file_dialog("transfer-save-as", FileDialog::open_folder().title(title));
}

pub fn open_manager(ui: &mut Ui<'_>) {
    // 对话框状态由当前 CPUI 窗口持有，不由共享下载队列决定。
    ui.open_dialog(DIALOG);
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    ensure_rules_loaded(&mut chat.transfers);
    if ui.shortcut_pressed(Shortcut::command('d').shift()) {
        open_manager(ui);
    }
    super::quoted::show_save(ui, chat);

    let window = ui.window();
    if chat.transfers.pending_save_as.contains_key(&window) {
        match ui.file_dialog_outcome("transfer-save-as") {
            Some(FileDialogOutcome::Chosen(paths)) => {
                if let Some(save) = chat.transfers.pending_save_as.remove(&window)
                    && let Some(folder) = paths.first().cloned()
                    && let Some(index) = chat
                        .rooms
                        .iter()
                        .position(|r| r.account == save.account && r.id == save.room)
                {
                    start_chat_download(ui, chat, index, &save.file, Some(folder));
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.transfers.pending_save_as.remove(&window);
            }
            Some(_) | None => {}
        }
    }

    if let Some(&(acc, rid)) = chat.transfers.pending_room_dir.get(&window) {
        match ui.file_dialog_outcome(("transfer-room-dir", rid)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.transfers.pending_room_dir.remove(&window);
                if let Some(folder) = paths.first().cloned()
                    && let Some(index) = chat
                        .rooms
                        .iter()
                        .position(|r| r.account == acc && r.id == rid)
                {
                    set_room_download_path(chat, index, folder);
                    ui.toast("已更新本会话下载目录").success();
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.transfers.pending_room_dir.remove(&window);
            }
            Some(_) | None => {}
        }
    }

    show_video_dialog(ui, chat);
    show_manager_dialog(ui, chat);
}

fn show_manager_dialog(ui: &mut Ui<'_>, chat: &mut Chat) {
    if !ui.is_dialog_open(DIALOG) {
        return;
    }

    let current_index = windows::index(chat, ui.window());
    let mut close = false;
    let mut clear_done = false;
    let mut toggle_auto = false;
    let mut pick_dir = false;

    let auto_enabled = current_index
        .and_then(|i| chat.rooms.get(i))
        .and_then(|r| {
            r.auto_download.or_else(|| {
                chat.transfers
                    .rules
                    .get(&(r.account, r.remote_id))
                    .map(|rule| rule.auto_download)
            })
        })
        .unwrap_or(false);
    let room_dir = current_index
        .and_then(|i| chat.rooms.get(i))
        .and_then(|r| {
            r.download_path.clone().or_else(|| {
                chat.transfers
                    .rules
                    .get(&(r.account, r.remote_id))
                    .map(|rule| rule.path.clone())
                    .filter(|s| !s.is_empty())
            })
        })
        .unwrap_or_else(|| default_download_dir(chat).to_string_lossy().into_owned());

    let any_active = chat.transfers.jobs.iter().any(TransferJob::active);
    if any_active {
        ui.request_repaint_after(std::time::Duration::from_millis(120));
    }

    let (width, height) = ui.window_size();
    let width = (width - 60.0).clamp(260.0, 480.0);
    let height = (height - 160.0).clamp(260.0, 520.0);
    let t = ui.theme();
    ui.dialog(DIALOG)
        .title("文件传输与自动下载")
        .children(|ui| {
            ui.column().w(width).h(height).gap(10).children(|ui| {
                if current_index.is_some() {
                    ui.column()
                        .w_fill()
                        .p(8)
                        .gap(6)
                        .rounded(8)
                        .bg(t.muted)
                        .children(|ui| {
                            ui.row().w_fill().items_center().gap(8).children(|ui| {
                                let mut auto = auto_enabled;
                                if ui.switch(&mut auto, "当前会话收到文件时自动下载").changed()
                                {
                                    toggle_auto = true;
                                }
                                ui.spacer();
                                if ui.button("设置下载目录").outline().small().clicked() {
                                    pick_dir = true;
                                }
                            });
                            ui.text(format!("保存目录：{room_dir}"))
                                .text_sm()
                                .muted()
                                .truncate();
                        });
                }
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(format!("下载任务 ({})", chat.transfers.jobs.len()))
                        .font_semibold();
                    ui.spacer();
                    if ui.button("清理已完成").ghost().small().clicked() {
                        clear_done = true;
                    }
                    if ui.button("关闭").ghost().small().clicked() {
                        close = true;
                    }
                });
                ui.scroll().fill().gap(6).children(|ui| {
                    if chat.transfers.jobs.is_empty() {
                        ui.text("暂无下载任务").muted().text_sm();
                        return;
                    }
                    for job in &chat.transfers.jobs {
                        show_job(ui, job);
                    }
                });
            });
        });

    if toggle_auto && let Some(idx) = current_index {
        toggle_room_auto_download(ui, chat, idx);
    }
    if pick_dir
        && let Some(idx) = current_index
        && let Some(r) = chat.rooms.get(idx)
    {
        chat.transfers
            .pending_room_dir
            .insert(ui.window(), (r.account, r.id));
        ui.show_file_dialog(
            ("transfer-room-dir", r.id),
            FileDialog::open_folder().title("选择本会话下载目录"),
        );
    }
    if clear_done {
        chat.transfers.clear_finished();
    }
    if close {
        ui.close_dialog(DIALOG);
    }
}

/// 闪传窗口只显示所属账号的闪传批次；关闭对话框不改变传输队列。
pub fn show_flash_downloads(ui: &mut Ui<'_>, transfers: &Transfers, owner: Option<(usize, i64)>) {
    if !ui.is_dialog_open(FLASH_DIALOG) {
        return;
    }
    let batches: Vec<_> = owner
        .into_iter()
        .flat_map(|(account, uin)| transfers.flash_batches(account, uin))
        .collect();
    if batches
        .iter()
        .flat_map(|jobs| jobs.iter())
        .any(TransferJob::active)
    {
        ui.request_repaint_after(std::time::Duration::from_millis(120));
    }

    let (width, height) = ui.window_size();
    let mut close = false;
    ui.dialog(FLASH_DIALOG)
        .title("闪传下载进度")
        .children(|ui| {
            ui.column()
                .w((width - 60.0).clamp(260.0, 560.0))
                .h((height - 155.0).clamp(230.0, 520.0))
                .gap(10)
                .children(|ui| {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.text("关闭此面板或闪传窗口，已入队的下载仍会继续。")
                            .muted()
                            .text_sm()
                            .truncate();
                        ui.spacer();
                        close = ui.button("关闭").ghost().small().clicked();
                    });
                    if batches.is_empty() {
                        ui.text("当前账号暂无闪传下载任务").muted().text_sm();
                        return;
                    }
                    show_progress(ui, batches.iter().flat_map(|jobs| jobs.iter()), "总计");
                    let multiple = batches.len() > 1;
                    ui.scroll().fill().gap(8).children(|ui| {
                        for jobs in batches {
                            if multiple {
                                show_progress(ui, jobs.iter(), "本批");
                            }
                            for job in jobs {
                                show_job(ui, job);
                            }
                        }
                    });
                });
        });
    if close {
        ui.close_dialog(FLASH_DIALOG);
    }
}

fn show_progress<'a>(ui: &mut Ui<'_>, jobs: impl Iterator<Item = &'a TransferJob>, label: &str) {
    let (mut total, mut done, mut failed) = (0, 0, 0);
    for job in jobs {
        total += 1;
        done += usize::from(job.status == JobStatus::Done);
        failed += usize::from(job.status == JobStatus::Failed);
    }
    let processed = done + failed;
    ui.column().w_fill().gap(4).children(|ui| {
        ui.text(format!(
            "{label}已处理 {processed}/{total} 项 · 完成 {done} · 失败 {failed}"
        ))
        .font_semibold();
        ui.progress(processed as f64 / f64::from(total)).w_fill();
    });
}

fn show_job(ui: &mut Ui<'_>, job: &TransferJob) {
    let loaded = job.progress.load(Ordering::Acquire);
    let total = job.expected_size.or_else(|| {
        let bytes = job.response_size.load(Ordering::Relaxed);
        (bytes > 0).then_some(bytes)
    });
    let status_text = match job.status {
        JobStatus::ResolvingUrl => "正在获取地址…".into(),
        JobStatus::Queued => "等待下载".into(),
        JobStatus::Downloading => match total {
            Some(total) => format!(
                "下载中 {} / {} KiB",
                loaded.div_ceil(1024),
                total.div_ceil(1024)
            ),
            None => format!("下载中 · 已下载 {loaded} 字节 · 总大小未知"),
        },
        JobStatus::Done => format!(
            "已完成：{}",
            job.saved_name.as_deref().unwrap_or(&job.file_name)
        ),
        JobStatus::Failed => format!("失败：{}", job.error.as_deref().unwrap_or("未知错误")),
    };
    let t = ui.theme();
    ui.key(("tx-job", job.id), |ui| {
        ui.row()
            .w_fill()
            .p(8)
            .gap(8)
            .rounded(6)
            .bg(t.muted)
            .items_center()
            .children(|ui| {
                ui.icon(IconName::File).size(18).text_color(t.accent);
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(&job.file_name).font_medium().truncate();
                    ui.text(&status_text)
                        .text_sm()
                        .text_color(if job.status == JobStatus::Failed {
                            t.danger
                        } else {
                            t.muted_foreground
                        })
                        .truncate();
                    if job.status == JobStatus::Downloading
                        && let Some(total) = total
                    {
                        ui.progress(loaded.min(total) as f64 / total as f64)
                            .w_fill();
                    }
                });
                if job.status == JobStatus::Done && ui.button("打开目录").ghost().small().clicked()
                {
                    open_path_externally(&job.folder);
                }
            });
    });
}
