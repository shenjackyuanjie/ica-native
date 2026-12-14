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
        let tr = crate::i18n::text(ui);
        let s = &mut self.draft;
        ui.text(tr.send_shortcut).font_medium();
        ui.segmented(&mut s.send_key)
            .w_fill()
            .aria_label(tr.send_shortcut)
            .children(|g| {
                g.item(SendKey::Enter, "Enter");
                g.item(SendKey::CtrlEnter, "Ctrl+Enter");
                g.item(SendKey::ShiftEnter, "Shift+Enter");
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
        // 只展示生效目录，不给手填入口：路径由窗口选择器写入，点完成才落盘。
        ui.text(
            crate::transfers::resolve_download_dir(&s.download_dir)
                .display()
                .to_string(),
        )
        .muted()
        .text_sm()
        .truncate();
        ui.text(tr.preferences_download_dir_hint).muted().text_sm();
        let mut pick = false;
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            pick = ui.button(tr.preferences_download_dir_choose).clicked();
            if !s.download_dir.trim().is_empty()
                && ui
                    .button(tr.preferences_download_dir_restore)
                    .ghost()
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
        let mut links = !s.reading.disable_links;
        if ui.switch(&mut links, tr.preferences_links).changed() {
            s.reading.disable_links = !links;
        }
        ui.switch(&mut s.reading.pangu_spacing, tr.preferences_pangu);
        Self::toggle(
            ui,
            &mut s.reading.pangu_send,
            tr.preferences_pangu_send,
            Some(tr.preferences_pangu_send_hint),
        );
        let mut detect = !s.reading.disable_type_detection;
        if ui
            .switch(&mut detect, tr.preferences_type_detection)
            .changed()
        {
            s.reading.disable_type_detection = !detect;
        }
        ui.text(tr.preferences_alerts).font_medium();
        ui.segmented(&mut s.alerts)
            .w_fill()
            .aria_label(tr.preferences_alerts)
            .children(|g| {
                g.item(Alerts::Off, tr.preferences_alerts_off);
                g.item(Alerts::Direct, tr.preferences_alerts_direct);
                g.item(Alerts::All, tr.preferences_alerts_all);
            });
        if s.alerts != Alerts::Off {
            ui.switch(&mut s.quiet_nights, tr.preferences_quiet_nights);
            ui.text(tr.preferences_quiet_nights_hint).muted().text_sm();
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
            .aria_label(tr.preferences_notify_level);
        });
        ui.text(tr.preferences_notify_level_hint).muted().text_sm();
        let mut count_all = !s.reading.mute_all;
        if ui.switch(&mut count_all, tr.preferences_mute_all).changed() {
            s.reading.mute_all = !count_all;
        }
        ui.text(tr.preferences_mute_all_hint).muted().text_sm();
        let mut automatic = !s.reading.manual_images;
        if ui
            .switch(&mut automatic, tr.preferences_auto_images)
            .changed()
        {
            s.reading.manual_images = !automatic;
        }
        let mut thumbnails = !s.reading.original_images;
        if ui
            .switch(&mut thumbnails, tr.preferences_thumbnails)
            .changed()
        {
            s.reading.original_images = !thumbnails;
        }
        ui.text(tr.preferences_thumbnails_hint).muted().text_sm();
        let mut paging = !s.reading.single_image;
        if ui.switch(&mut paging, tr.preferences_paging).changed() {
            s.reading.single_image = !paging;
        }
        let mut gestures = !s.reading.disable_gestures;
        if ui.switch(&mut gestures, tr.preferences_gestures).changed() {
            s.reading.disable_gestures = !gestures;
        }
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
                g.item(StickerSort::Default, tr.preferences_sticker_sort_default);
                g.item(StickerSort::Newest, tr.preferences_sticker_sort_newest);
                g.item(StickerSort::Oldest, tr.preferences_sticker_sort_oldest);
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
                );
                g.item(
                    StickerPanelLayout::Bottom,
                    tr.preferences_sticker_panel_bottom,
                );
            });
        ui.text(tr.preferences_sticker_panel_hint).muted().text_sm();
        Self::toggle(
            ui,
            &mut s.reading.hide_videos,
            tr.preferences_hide_videos,
            None,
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
                    OptimizeMethod::InfiniteLoading,
                    tr.preferences_history_loading_infinite,
                );
                g.item(
                    OptimizeMethod::Scroll,
                    tr.preferences_history_loading_scroll,
                );
                g.item(OptimizeMethod::None, tr.preferences_history_loading_none);
            });
        let loading_hint = match s.reading.optimize_method {
            OptimizeMethod::InfiniteLoading => tr.preferences_history_loading_infinite_hint,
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
                g.item(ImageQuality::Original, tr.preferences_image_original);
                g.item(ImageQuality::High, tr.preferences_image_high);
                g.item(ImageQuality::Standard, tr.preferences_image_standard);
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
