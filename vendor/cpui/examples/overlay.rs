//! A stopwatch in an overlay: a window without decorations that stays above the others, shows
//! what is behind it around its rounded shape, and lets the pointer through while locked.

use std::time::Instant;

use cpui::{App, IconName, Options, Ui, Window};

struct Stopwatch {
    started: Instant,
    /// The overlay lets the pointer through.
    locked: bool,
    /// Where the overlay was last, to open it there again.
    position: Option<(f32, f32)>,
}

impl Stopwatch {
    fn overlay() -> Window {
        Window::named("overlay")
    }

    fn main(&mut self, ui: &mut Ui<'_>) {
        ui.column().fill().p(20).gap(12).children(|ui| {
            ui.title("Stopwatch");
            let open = ui.is_window_open(Stopwatch::overlay());
            if ui.button("Show the overlay").disabled(open).clicked() {
                let mut options = Options::new("Stopwatch")
                    .size(220, 56)
                    .resizable(false)
                    .decorations(false)
                    .transparent(true)
                    .always_on_top(true)
                    .focused(false)
                    .skip_taskbar(true);
                if let Some((x, y)) = self.position {
                    options = options.position(x, y);
                }
                ui.open_window(Stopwatch::overlay(), options);
            }
            ui.switch(&mut self.locked, "Lock the overlay");
            ui.text("While locked, clicks on the overlay go to what is behind it.").muted();
        });
    }

    fn stopwatch(&mut self, ui: &mut Ui<'_>) {
        // The overlay gets no clicks while locked: the main window unlocks it.
        ui.set_click_through(self.locked);
        self.position = ui.window_position().or(self.position);
        let tenths = self.started.elapsed().as_millis() / 100;
        let (minutes, seconds) = (tenths / 600, tenths / 10 % 60);
        let bar = ui.row().fill().px(16).gap(8).items_center().rounded_full().bg_surface();
        bar.bordered().drag_window().children(|ui| {
            ui.text(format_args!("{minutes:02}:{seconds:02}.{}", tenths % 10)).mono();
            ui.spacer();
            if ui.button("Reset").small().ghost().clicked() {
                self.started = Instant::now();
            }
            if ui.button("Close").icon(IconName::Close).icon_only().small().ghost().clicked() {
                ui.close_window();
            }
        });
        ui.request_repaint();
    }
}

impl App for Stopwatch {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if ui.window() == Stopwatch::overlay() {
            self.stopwatch(ui);
        } else {
            self.main(ui);
        }
    }
}

fn main() -> Result<(), cpui::Error> {
    let app = Stopwatch {
        started: Instant::now(),
        locked: false,
        position: None,
    };
    cpui::run(Options::new("Stopwatch").size(360, 200), app)
}
