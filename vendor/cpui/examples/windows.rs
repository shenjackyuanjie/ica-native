//! Notes edited in their own windows, plus a settings window that restyles them all.

use cpui::{App, Appearance, IconName, Options, Theme, Ui, Window};

struct Note {
    id: u32,
    title: String,
    body: String,
}

const APPEARANCES: [(Appearance, &str); 3] = [
    (Appearance::System, "System"),
    (Appearance::Light, "Light"),
    (Appearance::Dark, "Dark"),
];

struct Notes {
    notes: Vec<Note>,
    next: u32,
    appearance: Appearance,
    font_size: u32,
}

impl Notes {
    fn note_window(id: u32) -> Window {
        Window::named(("note", id))
    }

    fn main(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().p(20).gap(12).children(|ui| {
            ui.row().w_fill().gap(8).children(|ui| {
                ui.title("Notes");
                ui.spacer();
                if ui.button("New").icon(IconName::Plus).primary().clicked() {
                    let id = self.next;
                    self.next += 1;
                    self.notes.push(Note {
                        id,
                        title: format!("Note {id}"),
                        body: String::new(),
                    });
                    let options = Options::new("Notes").size(420, 320);
                    ui.open_window(Notes::note_window(id), options);
                }
                if ui.button("Settings").icon(IconName::Settings).outline().clicked() {
                    let options = Options::new("Settings").size(360, 260).resizable(false);
                    ui.open_window(Window::named("settings"), options);
                }
            });
            let open = (self.notes.iter())
                .filter(|note| ui.is_window_open(Notes::note_window(note.id)))
                .count();
            ui.text(format_args!("{} notes, {open} open", self.notes.len())).muted();
            for note in &self.notes {
                ui.key(note.id, |ui| {
                    ui.card().children(|ui| {
                        ui.row().w_fill().gap(8).children(|ui| {
                            ui.heading(&note.title);
                            ui.spacer();
                            let edit = ui.button("Edit").icon(IconName::Edit).small().ghost();
                            if edit.clicked() {
                                let options = Options::new(&note.title).size(420, 320);
                                ui.open_window(Notes::note_window(note.id), options);
                            }
                        });
                        let preview = note.body.lines().next().unwrap_or("(empty)");
                        ui.text(preview).muted().truncate();
                    });
                });
            }
        });
    }

    fn note(ui: &mut Ui<'_>, note: &mut Note) {
        ui.set_title(&note.title);
        ui.column().fill().p(16).gap(10).children(|ui| {
            ui.text_input(&mut note.title).placeholder("Title");
            ui.text_input(&mut note.body).placeholder("Body").multiline(8);
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button("Done").primary().clicked() {
                    ui.close_window();
                }
            });
        });
    }

    fn settings(&mut self, ui: &mut Ui<'_>) {
        ui.form().children(|ui| {
            ui.field("Appearance").children(|ui| {
                if ui.select(&mut self.appearance, &APPEARANCES).changed() {
                    ui.set_appearance(self.appearance);
                }
            });
            ui.field("Font size").children(|ui| {
                if ui.slider(&mut self.font_size, 12..=18).changed() {
                    let size = self.font_size as f32;
                    ui.set_themes(
                        Theme::light().with_font_size(size),
                        Theme::dark().with_font_size(size),
                    );
                }
            });
        });
        ui.row().w_fill().px(20).pb(20).justify_end().children(|ui| {
            if ui.button("Done").primary().clicked() {
                ui.close_window();
            }
        });
    }
}

impl App for Notes {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let window = ui.window();
        if window == Window::named("settings") {
            return self.settings(ui);
        }
        let note = (self.notes.iter_mut()).find(|note| Notes::note_window(note.id) == window);
        match note {
            Some(note) => Notes::note(ui, note),
            None => self.main(ui),
        }
    }
}

fn main() -> Result<(), cpui::Error> {
    let notes = ["Groceries", "Meeting notes"]
        .into_iter()
        .zip(1..)
        .map(|(title, id)| Note {
            id,
            title: title.to_owned(),
            body: String::new(),
        })
        .collect();
    let app = Notes {
        notes,
        next: 3,
        appearance: Appearance::System,
        font_size: 14,
    };
    cpui::run(Options::new("Notes").size(480, 520), app)
}
