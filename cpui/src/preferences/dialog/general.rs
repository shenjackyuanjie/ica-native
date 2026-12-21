//! 常用页：语言、缩放、分组栏与头像等常用开关。

use crate::chat::shell::AvatarShape;
use crate::preferences::dialog::Editor;
use crate::preferences::{Language, Zoom};
use cpui::Ui;

impl Editor {
    pub fn general(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let connected = self.connected;
        let s = &mut self.draft;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(tr.preferences_language_label).font_medium();
            ui.spacer();
            ui.select(
                &mut s.lang,
                &[
                    (Language::Config, tr.preferences_language_config),
                    (Language::Simplified, "简体中文"),
                    (Language::Traditional, "繁體中文"),
                    (Language::English, "English"),
                    (Language::Japanese, "日本語"),
                    (Language::Korean, "한국어"),
                ],
            )
            .w(156)
            .aria_label(tr.preferences_language_aria)
            .aria_description(tr.preferences_language_hint);
        });
        ui.text(tr.preferences_language_hint)
            .w_fill()
            .text_sm()
            .muted();
        ui.text(tr.preferences_zoom).font_medium();
        ui.segmented(&mut s.display.zoom)
            .w_fill()
            .aria_label(tr.preferences_zoom)
            .children(|g| {
                for zoom in Zoom::ALL {
                    g.item(zoom, format!("{}%", zoom.percent()))
                        .aria_description(tr.preferences_zoom_tip);
                }
            });
        ui.text(tr.preferences_zoom_tip).w_fill().text_sm().muted();
        let mut rail = !s.hide_rail;
        Self::toggle(
            ui,
            &mut rail,
            tr.preferences_show_rail,
            Some(tr.preferences_show_rail_tip),
        );
        s.hide_rail = !rail;
        let mut badges = !s.hide_badges;
        Self::toggle(
            ui,
            &mut badges,
            tr.preferences_show_badges,
            Some(tr.preferences_show_badges_tip),
        );
        s.hide_badges = !badges;
        if badges {
            ui.segmented(&mut s.count_messages)
                .w_fill()
                .aria_label(tr.preferences_badge_unit)
                .children(|group| {
                    group
                        .item(false, tr.preferences_badge_rooms)
                        .aria_description(tr.preferences_badge_unit_tip);
                    group
                        .item(true, tr.preferences_badge_messages)
                        .aria_description(tr.preferences_badge_unit_tip);
                });
            ui.text(tr.preferences_badge_unit_tip)
                .w_fill()
                .text_sm()
                .muted();
        }
        Self::toggle(
            ui,
            &mut s.hide_previews,
            tr.preferences_hide_previews,
            Some(tr.preferences_hide_previews_hint),
        );
        Self::toggle(
            ui,
            &mut s.hide_images,
            tr.preferences_hide_images,
            Some(tr.preferences_hide_images_tip),
        );
        let mut avatars = !s.hide_avatars;
        Self::toggle_with(
            ui,
            &mut avatars,
            tr.preferences_avatars,
            connected.then_some(tr.preferences_avatars_hint),
            |ui| {
                ui.select(
                    &mut s.reading.avatar_shape,
                    &[
                        (AvatarShape::Circle, tr.preferences_avatar_circle),
                        (AvatarShape::Rounded, tr.preferences_avatar_rounded),
                    ],
                )
                .w(144)
                .aria_label(tr.preferences_avatar_shape)
                .aria_description(tr.preferences_avatar_shape_tip);
            },
        );
        ui.text(tr.preferences_avatar_shape_tip)
            .w_fill()
            .text_sm()
            .muted();
        s.hide_avatars = !avatars;
        let mut speaker = !s.reading.hide_speaker_avatar;
        Self::toggle(
            ui,
            &mut speaker,
            tr.preferences_speaker,
            Some(tr.preferences_speaker_tip),
        );
        s.reading.hide_speaker_avatar = !speaker;
        if connected && cfg!(windows) {
            let mut tray = !s.reading.quit_on_close;
            Self::toggle(
                ui,
                &mut tray,
                tr.preferences_tray,
                Some(tr.preferences_tray_tip),
            );
            s.reading.quit_on_close = !tray;
        }
        // 会话列表与托盘的新选项放在页面末尾，既有控件的位置保持不变。
        Self::toggle(
            ui,
            &mut s.reading.show_unread_badge,
            tr.preferences_show_unread_badge,
            Some(tr.preferences_show_unread_badge_tip),
        );
        Self::toggle(
            ui,
            &mut s.reading.select_marks_read,
            tr.preferences_select_marks_read,
            Some(tr.preferences_select_marks_read_tip),
        );
        Self::toggle(
            ui,
            &mut s.reading.sort_priority,
            tr.preferences_sort_priority,
            Some(tr.preferences_sort_priority_tip),
        );
        Self::toggle(
            ui,
            &mut s.reading.clean_group_names,
            tr.preferences_clean_group_names,
            Some(tr.preferences_clean_group_names_tip),
        );
    }
}
