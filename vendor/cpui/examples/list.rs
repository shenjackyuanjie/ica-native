//! A virtual list of 100,000 rows.

use cpui::{Align, App, Options, Ui};

const ROWS: usize = 100_000;

struct List {
    selected: Option<usize>,
}

impl App for List {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        ui.row().w_fill().px(16).py(10).gap(12).children(|ui| {
            ui.heading(format_args!("{ROWS} rows"));
            match self.selected {
                Some(i) => ui.text(format_args!("Row {} selected", i + 1)).muted(),
                None => ui.text("Click a row to select it").muted(),
            };
        });
        let stripe = t.background.mix(t.foreground, 0.035);
        let selected = self.selected;
        let mut clicked = None;
        ui.list(ROWS).row_height(28).fill().show(|ui, i| {
            let background = if selected == Some(i) {
                t.background.mix(t.accent, 0.18)
            } else if i % 2 == 1 {
                stripe
            } else {
                t.background
            };
            ui.row().fill().px(16).gap(12).bg(background).children(|ui| {
                ui.text(i + 1).muted().w(52).text_align(Align::End);
                if ui.button("Select").small().clicked() {
                    clicked = Some(i);
                }
                ui.text(format_args!(
                    "Row {}: only visible rows are laid out and painted",
                    i + 1
                ));
            });
        });
        if clicked.is_some() {
            self.selected = clicked;
        }
    }
}

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("CPUI Virtual List").size(720, 640);
    cpui::run(options, List { selected: None })
}
