//! 媒体页：图片与视频的加载、查看方式，以及超级表情和贴图呈现。

use crate::preferences::dialog::Editor;
use crate::preferences::{StickerPanelLayout, StickerSort};
use cpui::Ui;

impl Editor {
    pub fn media(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let s = &mut self.draft;
        // 图片：加载、隐藏与内置看图窗口。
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
        Self::toggle(
            ui,
            &mut s.hide_images,
            tr.preferences_hide_images,
            Some(tr.preferences_hide_images_tip),
        );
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
            &mut s.reading.allow_multiple_image_windows,
            tr.preferences_multiple_image_windows,
            Some(tr.preferences_multiple_image_windows_hint),
        );
        Self::toggle(
            ui,
            &mut s.reading.system_image_viewer,
            tr.preferences_system_viewer,
            Some(tr.preferences_system_viewer_hint),
        );
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
        // 视频：隐藏或交给系统播放器。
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
        ui.row().w_fill().h(1).bg(border);
        // 表情与贴图：超级表情渲染、本地贴图排序和面板布局。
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
        Self::toggle(
            ui,
            &mut s.reading.auto_sticker_sync,
            "自动双向同步贴图",
            Some("仅同步当前 Bridge 账号的贴图库，不上传公共贴图；关闭后仍可手动同步。"),
        );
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
        ui.row().w_fill().h(1).bg(border);
        self.image_filename(ui);
    }
}
