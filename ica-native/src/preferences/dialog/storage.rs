//! 存储页：默认下载目录、图片缓存与单张图片下载上限。

use crate::preferences::dialog::Editor;
use cpui::{FileDialog, Ui};

/// 下载目录只用窗口选择器写入，结果按固定 key 取回。
const DOWNLOAD_DIR: &str = "preferences-download-dir";

impl Editor {
    pub fn storage(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let s = &mut self.draft;
        ui.text(tr.preferences_download_dir).font_semibold();
        // 只展示生效目录，不给手填入口：路径由窗口选择器写入，点应用或完成才落盘。
        let resolved_download_dir = crate::media::transfers::resolve_download_dir(&s.download_dir)
            .display()
            .to_string();
        ui.text(&resolved_download_dir)
            .muted()
            .text_sm()
            .truncate()
            .tooltip(&resolved_download_dir);
        ui.text(tr.preferences_download_dir_hint).muted().text_sm();
        let mut pick = false;
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            pick = ui
                .button(tr.preferences_download_dir_choose)
                .tooltip(tr.preferences_download_choose_tip)
                .clicked();
            if !s.download_dir.trim().is_empty()
                && ui
                    .button(tr.preferences_download_dir_restore)
                    .ghost()
                    .tooltip(tr.preferences_download_restore_tip)
                    .clicked()
            {
                s.download_dir.clear();
            }
        });
        if let Some([folder]) = ui.file_dialog_result(DOWNLOAD_DIR) {
            s.download_dir = folder.display().to_string();
        }
        if pick {
            ui.show_file_dialog(
                DOWNLOAD_DIR,
                FileDialog::open_folder().title(tr.preferences_download_dir_choose),
            );
        }
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
        // 聊天图片的磁盘缓存与只读查看入口放在一起。
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(tr.preferences_chat_image_cache_days)
                .font_medium()
                .w_fill();
            ui.number_input(
                &mut s.reading.chat_image_cache_days,
                ica_config::cpui::Reading::CHAT_IMAGE_CACHE_DAYS,
            )
            .w(112)
            .aria_label(tr.preferences_chat_image_cache_days)
            .aria_description(tr.preferences_chat_image_cache_days_hint);
        });
        ui.text(tr.preferences_chat_image_cache_days_hint)
            .muted()
            .text_sm();
        Self::toggle(
            ui,
            &mut s.reading.local_database_mirror,
            tr.preferences_local_database_mirror,
            Some(tr.preferences_local_database_mirror_hint),
        );
        Self::toggle(
            ui,
            &mut s.reading.archive_large_chat_images,
            tr.chat_archive_large,
            Some(tr.chat_archive_large_hint),
        );
        if ui.button(tr.cache_overview_open).clicked() {
            crate::preferences::cache_overview::open(ui);
        }
        ui.row().w_fill().h(1).bg(border);
        // 下载上限仍在存储页，和目录、缓存一起构成下载与落盘设置。
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(tr.preferences_chat_image_limit)
                .font_medium()
                .w_fill();
            ui.number_input(
                &mut s.reading.chat_image_limit_mib,
                ica_config::cpui::Reading::CHAT_IMAGE_LIMIT_MIB,
            )
            .w(112)
            .aria_label(tr.preferences_chat_image_limit)
            .aria_description(tr.preferences_chat_image_limit_hint);
            ui.text("MiB").muted().text_sm();
        });
        ui.text(tr.preferences_chat_image_limit_hint)
            .muted()
            .text_sm();
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(tr.preferences_chat_image_concurrency)
                .font_medium()
                .w_fill();
            ui.number_input(
                &mut s.reading.chat_image_concurrency,
                ica_config::cpui::Reading::CHAT_IMAGE_CONCURRENCY,
            )
            .w(112)
            .aria_label(tr.preferences_chat_image_concurrency)
            .aria_description(tr.preferences_chat_image_concurrency_hint);
        });
        ui.text(tr.preferences_chat_image_concurrency_hint)
            .muted()
            .text_sm();
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(tr.preferences_chat_file_upload_limit)
                .font_medium()
                .w_fill();
            ui.number_input(
                &mut s.reading.chat_file_upload_limit_mib,
                ica_config::cpui::Reading::CHAT_FILE_UPLOAD_LIMIT_MIB,
            )
            .w(112)
            .aria_label(tr.preferences_chat_file_upload_limit)
            .aria_description(tr.preferences_chat_file_upload_limit_hint);
            ui.text("MiB").muted().text_sm();
        });
        ui.text(tr.preferences_chat_file_upload_limit_hint)
            .muted()
            .text_sm();
    }
}
