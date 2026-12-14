//! Basic widgets.

use cpui::{App, Options, Ui};

#[derive(Default)]
struct Hello {
    count: u32,
    agree: bool,
    name: String,
    sent: u32,
}

impl App for Hello {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().w_fill().p(24).gap(14).children(|ui| {
            ui.heading("Hello, CPUI");
            ui.text("An immediate-mode UI framework rendered on the CPU: no GPU context, less resident memory.")
                .muted();
            ui.row().gap(8).children(|ui| {
                if ui
                    .button(format_args!("Clicked {}", self.count))
                    .primary()
                    .clicked()
                {
                    self.count += 1;
                }
                ui.checkbox(&mut self.agree, "Got it");
            });
            ui.row().w_fill().gap(8).children(|ui| {
                let input = ui.text_input(&mut self.name);
                let submitted = input.placeholder("Type here; input methods work").submitted();
                if ui.button("Send").clicked() || submitted {
                    self.sent += 1;
                }
            });
            ui.text(format_args!(
                "Text: {} (sent {} times)",
                self.name, self.sent
            ))
            .muted();
        });
    }
}

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("Hello CPUI");
    // A browser has no system fonts.
    #[cfg(target_arch = "wasm32")]
    let options = options
        .font(cpui::FontSpec::Bytes(include_bytes!(
            "../../../assets/fonts/Inter-Regular.ttf"
        )))
        .font(cpui::FontSpec::Bytes(include_bytes!(
            "../../../assets/fonts/Inter-SemiBold.ttf"
        )));
    cpui::run(options, Hello::default())
}
