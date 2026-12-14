//! The application's text from Fluent files, in the user's language and switchable while
//! running: `cargo run -p cpui --example i18n --features i18n`.

use cpui::i18n::Translations;
use cpui::{App, Options, Ui, t};

/// The translations, embedded in the program. A test checks them (`tests/i18n.rs`).
fn translations() -> Translations {
    Translations::new()
        .add("en-US", include_str!("locales/en-US/app.ftl"))
        .add("zh-CN", include_str!("locales/zh-CN/app.ftl"))
}

/// Each language under its own name, which is not translated.
const LANGUAGES: [(&str, &str); 2] = [("en-US", "English"), ("zh-CN", "简体中文")];

#[derive(Default)]
struct Notes {
    files: u32,
    language: usize,
}

impl App for Notes {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().p(24).gap(16).children(|ui| {
            let changed = ui.segmented(&mut self.language).small().children(|g| {
                for (i, (_, name)) in LANGUAGES.iter().enumerate() {
                    g.item(i, name);
                }
            });
            if changed {
                // The dialog's Cancel button, a framework text, switches too.
                ui.set_language(LANGUAGES[self.language].0);
                ui.set_title(t!("title"));
            }
            ui.heading(t!("title"));
            ui.text(t!("files-selected", count = self.files)).muted();
            ui.row().gap(8).children(|ui| {
                let add = ui.button(t!("add-file")).tooltip(t!("add-file.tooltip"));
                if add.clicked() {
                    self.files += 1;
                }
                let delete = ui.button(t!("delete")).danger().disabled(self.files == 0);
                if delete.clicked() {
                    ui.open_dialog("delete");
                }
            });
        });
        let confirmed = ui
            .alert_dialog("delete", t!("delete-title"))
            .description(t!("delete-body", count = self.files))
            .confirm(t!("delete"))
            .danger()
            .confirmed();
        if confirmed {
            ui.toast(t!("deleted", count = self.files));
            self.files = 0;
        }
    }
}

fn main() -> Result<(), cpui::Error> {
    // Chooses the user's language, and the framework's text follows.
    translations().install();
    let current = cpui::i18n::language().unwrap_or_default();
    let app = Notes {
        language: LANGUAGES.iter().position(|(tag, _)| *tag == current).unwrap_or(0),
        ..Notes::default()
    };
    cpui::run(Options::new(t!("title").to_string()).size(420, 260), app)
}
