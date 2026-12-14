//! Records draw commands in `ui.canvas` and animates at the refresh rate.

use std::time::Instant;

use cpui::{App, Color, Options, Rect, Sizing, Ui};

const BARS: usize = 48;

struct Waves {
    start: Instant,
    last: Instant,
    fps: f32,
    paused: bool,
}

impl App for Waves {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        if dt > 0.0 {
            self.fps = self.fps * 0.9 + 0.1 / dt;
        }
        ui.row().w_fill().px(16).py(10).gap(12).children(|ui| {
            if ui.button(if self.paused { "Resume" } else { "Pause" }).clicked() {
                self.paused = !self.paused;
            }
            let fps = if self.paused { 0.0 } else { self.fps };
            ui.text(format_args!("{fps:.0} fps")).muted();
        });

        let t = self.start.elapsed().as_secs_f32();
        ui.canvas(Sizing::FILL, Sizing::FILL).paint(|p| {
            let (w, h) = p.size();
            p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0x101418));
            p.opaque();
            let bar = w / BARS as f32;
            for i in 0..BARS {
                let phase = i as f32 * 0.35;
                let level = 0.5 + 0.45 * (t * 2.2 + phase).sin() * (t * 0.7 + phase * 0.5).cos();
                let hue = i as f32 / BARS as f32;
                let color = Color {
                    r: 0.25 + 0.6 * hue,
                    g: 0.55,
                    b: 0.95 - 0.5 * hue,
                    a: 1.0,
                };
                let height = level * h * 0.85;
                let rect = Rect::new(i as f32 * bar + 2.0, h - height, bar - 4.0, height);
                p.rounded(rect, 3.0, color);
            }
        });
        if !self.paused {
            ui.request_repaint();
        }
    }
}

fn main() -> Result<(), cpui::Error> {
    let options = Options::new("CPUI Canvas");
    let now = Instant::now();
    cpui::run(
        options,
        Waves {
            start: now,
            last: now,
            fps: 60.0,
            paused: false,
        },
    )
}
