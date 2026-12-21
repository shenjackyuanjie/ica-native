//! 媒体页中的图片文件名时间戳设置、预设及示例。

use chrono::Local;
use cpui::Ui;

use super::Editor;
use crate::preferences::image_filename::{DEFAULT_FORMAT, READABLE_FORMAT, format_timestamp};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Preset {
    Compact,
    Readable,
    Custom,
}

impl Editor {
    pub fn image_filename(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let prefs = &mut self.draft.image_filename;
        Self::toggle(
            ui,
            &mut prefs.timestamp,
            tr.preferences_image_filename_timestamp,
            None,
        );
        let mut preset = match prefs.format.as_str() {
            DEFAULT_FORMAT if !self.editing_custom_image_filename => Preset::Compact,
            READABLE_FORMAT if !self.editing_custom_image_filename => Preset::Readable,
            _ => Preset::Custom,
        };
        let old = preset;
        ui.select(
            &mut preset,
            &[
                (Preset::Compact, "20261221-234034"),
                (Preset::Readable, "2026-12-21_23-40-34"),
                (Preset::Custom, tr.preferences_image_filename_custom),
            ],
        )
        .w_fill()
        .aria_label(tr.preferences_image_filename_format);
        if preset != old {
            self.editing_custom_image_filename = preset == Preset::Custom;
            match preset {
                Preset::Compact => prefs.format = DEFAULT_FORMAT.to_owned(),
                Preset::Readable => prefs.format = READABLE_FORMAT.to_owned(),
                Preset::Custom => {}
            }
        }
        if preset == Preset::Custom {
            ui.text_input(&mut prefs.format)
                .w_fill()
                .placeholder(DEFAULT_FORMAT)
                .aria_label(tr.preferences_image_filename_custom);
            ui.text(tr.preferences_image_filename_hint)
                .muted()
                .text_sm();
        }
        if let Some(suffix) = format_timestamp(&Local::now(), &prefs.format) {
            let example = if prefs.timestamp {
                format!("ica-image-{suffix}.jpg")
            } else {
                "ica-image.jpg".to_owned()
            };
            ui.text(example).muted().text_sm();
        } else {
            ui.text(tr.preferences_image_filename_invalid).text_sm();
        }
    }
}
