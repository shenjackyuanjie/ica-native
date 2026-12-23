//! 传输管理窗口与文件选择对话框。

use std::sync::atomic::Ordering;

use cpui::{FileDialog, FileDialogOutcome, IconName, Shortcut, Ui};

use crate::app::windows;
use crate::media::transfers::{
    DIALOG, JobStatus, TransferJob, Transfers, default_download_dir, ensure_rules_loaded,
    queue::start_download,
    rules::{set_room_download_path, toggle_room_auto_download},
    video::{open_path_externally, show_video_dialog},
};
use crate::model::Chat;

pub const FLASH_DIALOG: &str = "ica-flash-downloads";

pub fn open_manager(chat: &mut Chat) {
    ensure_rules_loaded(&mut chat.transfers);
    chat.transfers.open = true;
    chat.transfers.opening = true;
}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    ensure_rules_loaded(&mut chat.transfers);
    if ui.shortcut_pressed(Shortcut::command('d').shift()) {
        open_manager(chat);
    }
    super::quoted::show_save(ui, chat);

    if let Some((acc, rid, file)) = chat.transfers.pending_save_as.clone()
        && let Some(index) = chat
            .rooms
            .iter()
            .position(|r| r.account == acc && r.id == rid)
    {
        match ui.file_dialog_outcome(("transfer-save-as", rid)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.transfers.pending_save_as = None;
                if let Some(folder) = paths.first() {
                    start_download(ui, chat, index, &file, Some(folder.clone()), false);
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.transfers.pending_save_as = None;
            }
            Some(_) | None => {}
        }
    }

    if let Some((acc, rid)) = chat.transfers.pending_room_dir
        && let Some(index) = chat
            .rooms
            .iter()
            .position(|r| r.account == acc && r.id == rid)
    {
        match ui.file_dialog_outcome(("transfer-room-dir", rid)) {
            Some(FileDialogOutcome::Chosen(paths)) => {
                chat.transfers.pending_room_dir = None;
                if let Some(folder) = paths.first() {
                    set_room_download_path(chat, index, folder.clone());
                    ui.toast("已更新本会话下载目录").success();
                }
            }
            Some(FileDialogOutcome::Cancelled | FileDialogOutcome::Unavailable) => {
                chat.transfers.pending_room_dir = None;
            }
            Some(_) | None => {}
        }
    }

    show_video_dialog(ui, chat);
    show_manager_dialog(ui, chat);
}

fn show_manager_dialog(ui: &mut Ui<'_>, chat: &mut Chat) {
    if std::mem::take(&mut chat.transfers.opening) {
        ui.open_dialog(DIALOG);
    }
    if !chat.transfers.open {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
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

    let height = (ui.window_size().1 - 160.0).clamp(260.0, 520.0);
    let t = ui.theme();
    ui.dialog(DIALOG)
        .title("文件传输与自动下载")
        .children(|ui| {
            ui.column().w(480).h(height).gap(10).children(|ui| {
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
        chat.transfers.pending_room_dir = Some((r.account, r.id));
        ui.show_file_dialog(
            ("transfer-room-dir", r.id),
            FileDialog::open_folder().title("选择本会话下载目录"),
        );
    }
    if clear_done {
        chat.transfers.clear_finished();
    }
    if close || !ui.is_dialog_open(DIALOG) {
        chat.transfers.open = false;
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
    let loaded = job.progress.load(Ordering::Relaxed);
    let status_text = match job.status {
        JobStatus::ResolvingUrl => "正在获取地址…".into(),
        JobStatus::Queued => "等待下载".into(),
        JobStatus::Downloading => match job.expected_size {
            Some(total) => format!(
                "下载中 {} / {} KiB",
                loaded.div_ceil(1024),
                total.div_ceil(1024)
            ),
            None => format!("下载中 {} KiB", loaded.div_ceil(1024)),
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
                        && let Some(total) = job.expected_size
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
