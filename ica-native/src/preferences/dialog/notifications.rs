//! 通知页：新消息提醒、免打扰、提醒优先级与未读提示。

use crate::preferences::Alerts;
use crate::preferences::dialog::Editor;
use cpui::Ui;

impl Editor {
    pub fn notifications(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let s = &mut self.draft;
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
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
        // 未读提示与分组统计同页：任务栏/托盘数字、@全体 是否计入分组计数。
        Self::toggle(
            ui,
            &mut s.reading.show_unread_badge,
            tr.preferences_show_unread_badge,
            Some(tr.preferences_show_unread_badge_tip),
        );
        let mut count_all = !s.reading.mute_all;
        Self::toggle(
            ui,
            &mut count_all,
            tr.preferences_mute_all,
            Some(tr.preferences_mute_all_hint),
        );
        s.reading.mute_all = !count_all;
    }
}
