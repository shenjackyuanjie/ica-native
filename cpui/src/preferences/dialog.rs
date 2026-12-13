use super::{Alerts, Chat, DIALOG, Font, Language, SendKey, Settings, Zoom};
use cpui::{Shortcut, Ui};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    General,
    Display,
    Chat,
}

#[derive(Default)]
pub struct Editor {
    page: Page,
    draft: Settings,
    avatars: Option<bool>,
}

/// 对话框放在侧栏之外，缩放预览跨过窄屏断点后仍可操作。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::i18n::text(ui);
    if ui.shortcut_pressed(Shortcut::command(',')) {
        ui.open_dialog(DIALOG);
    }
    let current = Settings::current(chat);
    if ui.is_dialog_open(DIALOG) && chat.preferences.editor.is_none() {
        chat.preferences.editor = Some(Editor {
            draft: current,
            avatars: chat.bridge.as_ref().map(|bridge| bridge.avatars.enabled()),
            ..Editor::default()
        });
    }
    let Some(editor) = &mut chat.preferences.editor else {
        return;
    };
    let before = editor.draft.display;
    let save = ui
        .dialog(DIALOG)
        .title(tr.preferences_title)
        .children(|ui| editor.show(ui, chat.preferences.store.warning));
    if save == Some(true) {
        let settings = editor.draft;
        if let (Some(enabled), Some(bridge)) = (editor.avatars, &chat.bridge) {
            bridge.avatars.set_enabled(enabled);
        }
        settings.apply(chat);
        settings.display.apply(ui);
        chat.preferences.store.save(ui, settings);
        chat.preferences.editor = None;
        ui.close_dialog(DIALOG);
    } else if !ui.is_dialog_open(DIALOG) {
        current.display.apply(ui);
        chat.preferences.editor = None;
    } else if before != editor.draft.display {
        editor.draft.display.apply(ui);
    }
}

impl Editor {
    fn show(&mut self, ui: &mut Ui<'_>, warning: Option<&str>) -> bool {
        let tr = crate::i18n::text(ui);
        let height = (ui.window_size().1 - 144.0).clamp(218.0, 398.0);
        ui.column().w_fill().h(height).gap(12).children(|ui| {
            ui.segmented(&mut self.page)
                .w_fill()
                .aria_label(tr.preferences_categories)
                .children(|g| {
                    g.item(Page::General, tr.preferences_page_general);
                    g.item(Page::Display, tr.preferences_page_display);
                    g.item(Page::Chat, tr.messages);
                });
            if let Some(warning) = warning {
                ui.text(warning).text_sm();
            }
            ui.scroll().fill().gap(12).children(|ui| match self.page {
                Page::General => self.general(ui),
                Page::Display => self.display(ui),
                Page::Chat => self.chat(ui),
            });
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if ui.button(tr.preferences_reset).ghost().clicked() {
                    self.draft = Settings::default();
                    self.avatars = self.avatars.map(|_| false);
                }
                ui.spacer();
                if ui.button(tr.preferences_cancel).ghost().clicked() {
                    ui.close_dialog(DIALOG);
                }
                ui.button(tr.preferences_done).primary().clicked()
            })
        })
    }

    fn general(&mut self, ui: &mut Ui<'_>) {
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
        ui.switch(&mut s.hide_previews, tr.preferences_hide_previews);
        ui.text(tr.preferences_hide_previews_hint).muted().text_sm();
        ui.switch(&mut s.hide_images, tr.preferences_hide_images);
        if let Some(avatars) = &mut self.avatars {
            ui.switch(avatars, tr.preferences_avatars);
            ui.text(tr.preferences_avatars_hint).muted().text_sm();
        }
    }

    fn display(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::i18n::text(ui);
        let d = &mut self.draft.display;
        ui.text(tr.preferences_theme).font_medium();
        ui.segmented(&mut d.dark)
            .w_fill()
            .aria_label(tr.preferences_theme)
            .children(|g| {
                g.item(false, tr.preferences_theme_light);
                g.item(true, tr.preferences_theme_dark);
            });
        ui.text(tr.preferences_font).font_medium();
        ui.segmented(&mut d.font)
            .w_fill()
            .aria_label(tr.preferences_font)
            .children(|g| {
                g.item(Font::System, tr.preferences_font_system);
                g.item(Font::Normal, tr.preferences_font_normal);
                g.item(Font::Large, tr.preferences_font_large);
            });
        ui.text(tr.preferences_density).font_medium();
        ui.segmented(&mut self.draft.compact)
            .w_fill()
            .aria_label(tr.preferences_density)
            .children(|g| {
                g.item(false, tr.preferences_density_comfortable);
                g.item(true, tr.preferences_density_compact);
            });
        ui.switch(&mut d.reduce_motion, tr.preferences_reduce_motion);
    }

    fn chat(&mut self, ui: &mut Ui<'_>) {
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
    }
}
