//! 消息页：发送键、提醒、图片与下载目录。

use crate::preferences::dialog::Editor;
use crate::preferences::{
    Alerts, ImageQuality, OptimizeMethod, SendKey, StickerPanelLayout, StickerSort,
};
use cpui::{FileDialog, Ui};

/// 下载目录只用窗口选择器写入，结果按固定 key 取回。
const DOWNLOAD_DIR: &str = "preferences-download-dir";

impl Editor {
    pub fn chat(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let s = &mut self.draft;
        ui.text(tr.send_shortcut).font_medium();
        ui.segmented(&mut s.send_key)
            .w_fill()
            .aria_label(tr.send_shortcut)
            .children(|g| {
                g.item(SendKey::Enter, "Enter")
                    .aria_description(tr.preferences_send_shortcut_tip);
                g.item(SendKey::CtrlEnter, "Ctrl+Enter")
                    .aria_description(tr.preferences_send_shortcut_tip);
                g.item(SendKey::ShiftEnter, "Shift+Enter")
                    .aria_description(tr.preferences_send_shortcut_tip);
            });
        ui.text(if s.send_key == SendKey::Enter {
            tr.preferences_send_hint_shift_enter
        } else {
            tr.preferences_send_hint_enter
        })
        .muted()
        .text_sm();
        // 下载目录放在消息页顶部：后面新增的媒体与历史选项不会把它挤出默认视口。
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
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
        ui.row().w_fill().h(1).bg(border);
        if ui.button(tr.cache_overview_open).clicked() {
            self.cache_overview.open(ui);
        }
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
            &mut s.reading.archive_large_chat_images,
            tr.chat_archive_large,
            Some(tr.chat_archive_large_hint),
        );
        ui.row().w_fill().h(1).bg(border);
        let mut links = !s.reading.disable_links;
        Self::toggle(
            ui,
            &mut links,
            tr.preferences_links,
            Some(tr.preferences_links_tip),
        );
        s.reading.disable_links = !links;
        Self::toggle(
            ui,
            &mut s.reading.pangu_spacing,
            tr.preferences_pangu,
            Some(tr.preferences_pangu_tip),
        );
        Self::toggle(
            ui,
            &mut s.reading.pangu_send,
            tr.preferences_pangu_send,
            Some(tr.preferences_pangu_send_hint),
        );
        Self::toggle(
            ui,
            &mut s.reading.carry_draft,
            tr.preferences_carry_draft,
            Some(tr.preferences_carry_draft_hint),
        );
        let mut detect = !s.reading.disable_type_detection;
        Self::toggle(
            ui,
            &mut detect,
            tr.preferences_type_detection,
            Some(tr.preferences_type_detection_tip),
        );
        s.reading.disable_type_detection = !detect;
        ui.text(tr.preferences_alerts).font_medium();
        ui.segmented(&mut s.alerts)
            .w_fill()
            .aria_label(tr.preferences_alerts)
            .children(|g| {
                g.item(Alerts::Off, tr.preferences_alerts_off)
                    .aria_description(tr.preferences_alerts_tip);
                g.item(Alerts::Direct, tr.preferences_alerts_direct)
                    .aria_description(tr.preferences_alerts_tip);
                g.item(Alerts::All, tr.preferences_alerts_all)
                    .aria_description(tr.preferences_alerts_tip);
            });
        ui.text(tr.preferences_alerts_tip)
            .w_fill()
            .text_sm()
            .muted();
        if s.alerts != Alerts::Off {
            Self::toggle(
                ui,
                &mut s.quiet_nights,
                tr.preferences_quiet_nights,
                Some(tr.preferences_quiet_nights_hint),
            );
        }
        // 手改配置可能落在范围外：渲染前归一，下拉不会出现空选。
        s.reading.notify_level = s.reading.notify_level.clamp(1, 5);
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(tr.preferences_notify_level).font_medium().w_fill();
            ui.select(
                &mut s.reading.notify_level,
                &[(1, "1"), (2, "2"), (3, "3"), (4, "4"), (5, "5")],
            )
            .w(72)
            .aria_label(tr.preferences_notify_level)
            .aria_description(tr.preferences_notify_level_hint);
        });
        ui.text(tr.preferences_notify_level_hint).muted().text_sm();
        let mut count_all = !s.reading.mute_all;
        Self::toggle(
            ui,
            &mut count_all,
            tr.preferences_mute_all,
            Some(tr.preferences_mute_all_hint),
        );
        s.reading.mute_all = !count_all;
        Self::toggle(
            ui,
            &mut s.reading.mention_admins_first,
            tr.preferences_mention_admins_first,
            Some(tr.preferences_mention_admins_first_hint),
        );
        let mut automatic = !s.reading.manual_images;
        Self::toggle(
            ui,
            &mut automatic,
            tr.preferences_auto_images,
            Some(tr.preferences_auto_images_tip),
        );
        s.reading.manual_images = !automatic;
        let mut thumbnails = !s.reading.original_images;
        Self::toggle(
            ui,
            &mut thumbnails,
            tr.preferences_thumbnails,
            Some(tr.preferences_thumbnails_hint),
        );
        s.reading.original_images = !thumbnails;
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
        let mut paging = !s.reading.single_image;
        Self::toggle(
            ui,
            &mut paging,
            tr.preferences_paging,
            Some(tr.preferences_paging_tip),
        );
        s.reading.single_image = !paging;
        Self::toggle(
            ui,
            &mut s.reading.loop_images,
            tr.preferences_loop_images,
            Some(tr.preferences_loop_images_tip),
        );
        let mut gestures = !s.reading.disable_gestures;
        Self::toggle(
            ui,
            &mut gestures,
            tr.preferences_gestures,
            Some(tr.preferences_gestures_tip),
        );
        s.reading.disable_gestures = !gestures;
        Self::toggle(
            ui,
            &mut s.reading.disable_super_face,
            tr.preferences_disable_super_face,
            Some(tr.preferences_disable_super_face_hint),
        );
        ui.text(tr.preferences_sticker_sort).font_medium();
        ui.segmented(&mut s.reading.sticker_sort)
            .w_fill()
            .aria_label(tr.preferences_sticker_sort)
            .children(|g| {
                g.item(StickerSort::Default, tr.preferences_sticker_sort_default)
                    .aria_description(tr.preferences_sticker_sort_hint);
                g.item(StickerSort::Newest, tr.preferences_sticker_sort_newest)
                    .aria_description(tr.preferences_sticker_sort_hint);
                g.item(StickerSort::Oldest, tr.preferences_sticker_sort_oldest)
                    .aria_description(tr.preferences_sticker_sort_hint);
            });
        ui.text(tr.preferences_sticker_sort_hint).muted().text_sm();
        ui.text(tr.preferences_sticker_panel).font_medium();
        ui.segmented(&mut s.reading.sticker_panel)
            .w_fill()
            .aria_label(tr.preferences_sticker_panel)
            .children(|g| {
                g.item(
                    StickerPanelLayout::Dialog,
                    tr.preferences_sticker_panel_dialog,
                )
                .aria_description(tr.preferences_sticker_panel_hint);
                g.item(
                    StickerPanelLayout::Bottom,
                    tr.preferences_sticker_panel_bottom,
                )
                .aria_description(tr.preferences_sticker_panel_hint);
            });
        ui.text(tr.preferences_sticker_panel_hint).muted().text_sm();
        Self::toggle(
            ui,
            &mut s.reading.hide_videos,
            tr.preferences_hide_videos,
            Some(tr.preferences_hide_videos_tip),
        );
        Self::toggle(
            ui,
            &mut s.reading.system_video_player,
            tr.preferences_system_video_player,
            Some(tr.preferences_system_video_player_hint),
        );
        ui.text(tr.preferences_history_loading).font_medium();
        ui.segmented(&mut s.reading.optimize_method)
            .w_fill()
            .aria_label(tr.preferences_history_loading)
            .children(|g| {
                g.item(
                    OptimizeMethod::Scroll,
                    tr.preferences_history_loading_scroll,
                )
                .aria_description(tr.preferences_history_loading_scroll_hint);
                g.item(OptimizeMethod::None, tr.preferences_history_loading_none)
                    .aria_description(tr.preferences_history_loading_none_hint);
            });
        let loading_hint = match s.reading.optimize_method {
            OptimizeMethod::Scroll => tr.preferences_history_loading_scroll_hint,
            OptimizeMethod::None => tr.preferences_history_loading_none_hint,
        };
        ui.text(loading_hint).muted().text_sm();
        Self::toggle(
            ui,
            &mut s.reading.fetch_history_on_open,
            tr.preferences_fetch_history_open,
            Some(tr.preferences_fetch_history_open_hint),
        );
        Self::toggle(
            ui,
            &mut s.reading.fetch_history_on_start,
            tr.preferences_fetch_history_start,
            Some(tr.preferences_fetch_history_start_hint),
        );
        Self::toggle(
            ui,
            &mut s.reading.silent_fetch_history,
            tr.preferences_silent_fetch_history,
            Some(tr.preferences_silent_fetch_history_hint),
        );
        ui.text(tr.preferences_image_quality).font_medium();
        ui.segmented(&mut s.reading.image_quality)
            .w_fill()
            .aria_label(tr.preferences_image_quality)
            .children(|g| {
                g.item(ImageQuality::Original, tr.preferences_image_original)
                    .aria_description(tr.preferences_image_quality_hint);
                g.item(ImageQuality::High, tr.preferences_image_high)
                    .aria_description(tr.preferences_image_quality_hint);
                g.item(ImageQuality::Standard, tr.preferences_image_standard)
                    .aria_description(tr.preferences_image_quality_hint);
            });
        ui.text(tr.preferences_image_quality_hint).muted().text_sm();
        Self::toggle(
            ui,
            &mut s.reading.system_image_viewer,
            tr.preferences_system_viewer,
            Some(tr.preferences_system_viewer_hint),
        );
    }
}
