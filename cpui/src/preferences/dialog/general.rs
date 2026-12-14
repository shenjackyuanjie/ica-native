//! 常用页：语言、缩放、分组栏与头像等常用开关。

use crate::preferences::dialog::Editor;
use crate::preferences::{Language, Zoom};
use crate::shell::AvatarShape;
use cpui::Ui;

impl Editor {
    pub fn general(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::i18n::text(ui);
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
            .tooltip(tr.preferences_language_hint);
        });
        ui.text(tr.preferences_zoom).font_medium();
        ui.segmented(&mut s.display.zoom)
            .w_fill()
            .aria_label(tr.preferences_zoom)
            .children(|g| {
                g.item(Zoom::Small, "90%");
                g.item(Zoom::Normal, "100%");
                g.item(Zoom::Large, "110%");
            });
        let mut rail = !s.hide_rail;
        if ui.switch(&mut rail, tr.preferences_show_rail).changed() {
            s.hide_rail = !rail;
        }
        let mut badges = !s.hide_badges;
        if ui.switch(&mut badges, tr.preferences_show_badges).changed() {
            s.hide_badges = !badges;
        }
        if badges {
            ui.segmented(&mut s.count_messages)
                .w_fill()
                .aria_label(tr.preferences_badge_unit)
                .children(|group| {
                    group.item(false, tr.preferences_badge_rooms);
                    group.item(true, tr.preferences_badge_messages);
                });
        }
        ui.switch(&mut s.hide_previews, tr.preferences_hide_previews);
        ui.text(tr.preferences_hide_previews_hint).muted().text_sm();
        ui.switch(&mut s.hide_images, tr.preferences_hide_images);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            let mut avatars = !s.hide_avatars;
            if ui.switch(&mut avatars, tr.preferences_avatars).changed() {
                s.hide_avatars = !avatars;
            }
            ui.spacer();
            ui.select(
                &mut s.reading.avatar_shape,
                &[
                    (AvatarShape::Circle, tr.preferences_avatar_circle),
                    (AvatarShape::Rounded, tr.preferences_avatar_rounded),
                ],
            )
            .w(144)
            .aria_label(tr.preferences_avatar_shape)
            .tooltip(tr.preferences_avatar_shape);
        });
        let mut speaker = !s.reading.hide_speaker_avatar;
        if ui.switch(&mut speaker, tr.preferences_speaker).changed() {
            s.reading.hide_speaker_avatar = !speaker;
        }
        if self.connected {
            ui.text(tr.preferences_avatars_hint).muted().text_sm();
            if cfg!(windows) {
                let mut tray = !s.reading.quit_on_close;
                if ui.switch(&mut tray, tr.preferences_tray).changed() {
                    s.reading.quit_on_close = !tray;
                }
            }
        }
        // 会话列表与托盘的新选项放在页面末尾，既有控件的位置保持不变。
        Self::toggle(
            ui,
            &mut s.reading.show_unread_badge,
            tr.preferences_show_unread_badge,
            None,
        );
        Self::toggle(
            ui,
            &mut s.reading.select_marks_read,
            tr.preferences_select_marks_read,
            None,
        );
        Self::toggle(
            ui,
            &mut s.reading.sort_priority,
            tr.preferences_sort_priority,
            None,
        );
        Self::toggle(
            ui,
            &mut s.reading.clean_group_names,
            tr.preferences_clean_group_names,
            None,
        );
    }
}
