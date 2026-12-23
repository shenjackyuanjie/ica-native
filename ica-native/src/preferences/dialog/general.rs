//! 常用页：语言、缩放、托盘与分组栏等会话列表设置。

use crate::preferences::dialog::Editor;
use crate::preferences::{ClearRoomsBehavior, Language, Zoom};
use cpui::Ui;

impl Editor {
    pub fn general(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let connected = self.connected;
        // 八档缩放比其余分段选项更宽：按约 30 个字宽预留，窄窗改用下拉。
        let narrow = ui.available_width() < 30.0 * ui.theme().font_size;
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
        // 八档缩放固定分段在窄窗会越过右边界，窄窗改用下拉以完整列出全部档位。
        if narrow {
            let choices: Vec<_> = Zoom::ALL
                .into_iter()
                .map(|zoom| (zoom, format!("{}%", zoom.percent())))
                .collect();
            ui.select(&mut s.display.zoom, &choices)
                .w_fill()
                .aria_label(tr.preferences_zoom)
                .aria_description(tr.preferences_zoom_tip);
        } else {
            ui.segmented(&mut s.display.zoom)
                .w_fill()
                .aria_label(tr.preferences_zoom)
                .children(|g| {
                    for zoom in Zoom::ALL {
                        g.item(zoom, format!("{}%", zoom.percent()))
                            .aria_description(tr.preferences_zoom_tip);
                    }
                });
        }
        ui.text(tr.preferences_zoom_tip).w_fill().text_sm().muted();
        Self::toggle(
            ui,
            &mut s.update_check,
            tr.preferences_update_check,
            Some(tr.preferences_update_check_hint),
        );
        Self::toggle(
            ui,
            &mut s.disable_quit_shortcut,
            tr.preferences_disable_quit_shortcut,
            Some(tr.preferences_disable_quit_shortcut_hint),
        );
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
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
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
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(tr.preferences_clear_rooms).font_medium();
            ui.spacer();
            ui.select(
                &mut s.reading.clear_rooms_behavior,
                &[
                    (
                        ClearRoomsBehavior::Disabled,
                        tr.preferences_clear_rooms_disabled,
                    ),
                    (ClearRoomsBehavior::Hour, tr.preferences_clear_rooms_hour),
                    (ClearRoomsBehavior::Day, tr.preferences_clear_rooms_day),
                    (ClearRoomsBehavior::Week, tr.preferences_clear_rooms_week),
                    (
                        ClearRoomsBehavior::AllUnpined,
                        tr.preferences_clear_rooms_all,
                    ),
                ],
            )
            .w(156)
            .aria_label(tr.preferences_clear_rooms)
            .aria_description(tr.preferences_clear_rooms_hint);
        });
        ui.text(tr.preferences_clear_rooms_hint)
            .w_fill()
            .text_sm()
            .muted();
    }
}
