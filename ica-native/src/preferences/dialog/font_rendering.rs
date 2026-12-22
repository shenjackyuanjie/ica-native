//! 字体渲染页：同一个窗口、同一组试样原位切换 A/B；深浅卡片只比较背景。

use crate::preferences::{Display, Font, FontAntialias, FontUi, RoomTitleWeight, title_weight};
use cpui::{Color, Ui};

use super::Editor;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    #[default]
    Draft,
    Saved,
}

impl Comparison {
    pub fn choose(self, saved: Display, draft: Display) -> Display {
        match self {
            Self::Draft => draft,
            Self::Saved => saved,
        }
    }
}

impl Editor {
    pub fn font_rendering(&mut self, ui: &mut Ui<'_>, saved: Display) {
        let tr = crate::app::i18n::text(ui);
        let display = &mut self.draft.display;
        let narrow = ui.available_width() < 29.0 * ui.theme().font_size;
        let antialias = [
            (FontAntialias::System, tr.preferences_system),
            (FontAntialias::Grayscale, tr.preferences_font_grayscale),
            (FontAntialias::Rgb, tr.preferences_font_rgb),
            (FontAntialias::Bgr, tr.preferences_font_bgr),
            (FontAntialias::VerticalRgb, tr.preferences_font_vrgb),
            (FontAntialias::VerticalBgr, tr.preferences_font_vbgr),
        ];
        ui.text(tr.preferences_font_antialias).font_semibold();
        if ui
            .select(&mut display.font_antialias, &antialias)
            .w_fill()
            .aria_label(tr.preferences_font_antialias)
            .aria_description(tr.preferences_font_antialias_tip)
            .changed()
        {
            self.font_comparison = Comparison::Draft;
        }
        ui.text(tr.preferences_font_antialias_tip)
            .w_fill()
            .text_sm()
            .muted();

        ui.text(tr.preferences_font_comparison).font_semibold();
        let sides = [
            (Comparison::Draft, tr.preferences_font_draft),
            (Comparison::Saved, tr.preferences_font_saved),
        ];
        if narrow {
            ui.select(&mut self.font_comparison, &sides)
                .w_fill()
                .aria_label(tr.preferences_font_comparison)
                .aria_description(tr.preferences_font_comparison_tip);
        } else {
            ui.segmented(&mut self.font_comparison)
                .w_fill()
                .aria_label(tr.preferences_font_comparison)
                .children(|g| {
                    for (side, label) in sides {
                        g.item(side, label)
                            .aria_description(tr.preferences_font_comparison_tip);
                    }
                });
        }
        let sample = self.font_comparison.choose(saved, *display);
        let light = |ui: &mut Ui<'_>| specimen(ui, tr.preferences_theme_light, sample, false);
        let dark = |ui: &mut Ui<'_>| specimen(ui, tr.preferences_theme_dark, sample, true);
        if narrow {
            light(ui);
            dark(ui);
        } else {
            let width = (ui.available_width() - 8.0) * 0.5;
            ui.row().w_fill().gap(8).children(|ui| {
                ui.column().w(width).children(light);
                ui.column().w(width).children(dark);
            });
        }
        ui.text(tr.preferences_font_comparison_tip)
            .w_fill()
            .text_sm()
            .muted();

        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
        let old_size = display.font;
        font_size(ui, &mut display.font);
        if display.font != old_size {
            self.font_comparison = Comparison::Draft;
        }

        ui.row().w_fill().h(1).bg(border);
        ui.text(tr.preferences_font_room_title).font_semibold();
        let weights = [
            (RoomTitleWeight::Regular, tr.preferences_font_regular),
            (RoomTitleWeight::Semibold, tr.preferences_font_semibold),
            (RoomTitleWeight::Bold, tr.preferences_font_bold),
        ];
        if ui
            .select(&mut display.room_title_weight, &weights)
            .w_fill()
            .aria_label(tr.preferences_font_room_title)
            .changed()
        {
            self.font_comparison = Comparison::Draft;
        }
        ui.text(tr.preferences_font_room_time).font_semibold();
        let mut time = display.room_time_size();
        if ui
            .number_input(&mut time, Display::ROOM_TIME_MIN..=Display::ROOM_TIME_MAX)
            .steppers_around()
            .w(64)
            .aria_label(tr.preferences_font_room_time)
            .changed()
        {
            display.room_time_size = Some(time);
            self.font_comparison = Comparison::Draft;
        }
        ui.text(tr.preferences_font_limits)
            .w_fill()
            .text_sm()
            .muted();
    }
}

fn specimen(ui: &mut Ui<'_>, name: &str, display: Display, dark: bool) {
    // 中性实色背景与同色系文字，可辨别实际 RGB/BGR 边缘而不是主题颜色。
    let (bg, fg, muted) = if dark {
        (0x202020, 0xf5f5f5, 0xc8c8c8)
    } else {
        (0xf7f7f7, 0x202020, 0x525252)
    };
    ui.column()
        .w_fill()
        .p(10)
        .gap(3)
        .bg(Color::hex(bg))
        .rounded(6)
        .children(|ui| {
            ui.text(name).text_sm().text_color(Color::hex(muted));
            ui.text("字体试样 Aa 123")
                .w_fill()
                .text_size(16)
                .font_weight(title_weight(display.room_title_weight))
                .text_color(Color::hex(fg));
            ui.text("简体中文 · Il1 O0 · 09:45")
                .w_fill()
                .text_size(u32::from(display.room_time_size()))
                .tabular_nums(true)
                .text_color(Color::hex(fg));
        });
}

fn font_size(ui: &mut Ui<'_>, font: &mut Font) {
    let tr = crate::app::i18n::text(ui);
    ui.text(tr.preferences_font).font_semibold();
    let mut px = Font::pixels(ui);
    let mut system = *font == Font::System;
    Editor::toggle(
        ui,
        &mut system,
        tr.preferences_system,
        Some(tr.preferences_system_font_tip),
    );
    if system != (*font == Font::System) {
        *font = if system {
            Font::System
        } else {
            Font::Pixels(px)
        };
    }
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if ui
            .number_input(&mut px, Font::MIN..=Font::MAX)
            .steppers_around()
            .w(64)
            .aria_label(tr.preferences_font)
            .aria_description(tr.preferences_font_hint)
            .changed()
        {
            *font = Font::Pixels(px);
        }
        if ui
            .slider(&mut px, Font::MIN..=Font::MAX)
            .w_fill()
            .step(1)
            .aria_label(tr.preferences_font)
            .aria_description(tr.preferences_font_hint)
            .changed()
        {
            *font = Font::Pixels(px);
        }
    });
    ui.text(tr.preferences_font_hint).w_fill().text_sm().muted();
}
