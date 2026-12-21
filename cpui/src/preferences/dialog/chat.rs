//! 消息页：发送键、消息显示与输入习惯、发送图片质量及历史加载。

use crate::preferences::dialog::Editor;
use crate::preferences::{ImageQuality, OptimizeMethod, SendKey};
use cpui::Ui;

impl Editor {
    pub fn chat(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let s = &mut self.draft;
        let mut clear_search = !s.keep_chat_list_search_on_open;
        Self::toggle(
            ui,
            &mut clear_search,
            tr.preferences_clear_chat_list_search,
            None,
        );
        s.keep_chat_list_search_on_open = !clear_search;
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
        Self::toggle(
            ui,
            &mut s.reading.mention_admins_first,
            tr.preferences_mention_admins_first,
            Some(tr.preferences_mention_admins_first_hint),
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
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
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
    }
}
