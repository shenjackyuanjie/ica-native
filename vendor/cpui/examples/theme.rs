//! Switches appearance, grays, accent, font size, radius and density at runtime, with custom
//! swatches.

use cpui::{
    App, Appearance, BaseColor, Color, CursorIcon, Options, Rect, Response, Theme, Ui, Widget,
};

const ACCENTS: [u32; 6] = [0x2563eb, 0x16a34a, 0x7c3aed, 0xea580c, 0xdb2777, 0xfacc15];

/// In logical pixels.
const SWATCH: f32 = 28.0;

/// A round color button that grows on hover and is ringed when selected.
struct Swatch {
    color: Color,
    selected: bool,
}

impl Widget for Swatch {
    fn show(self, ui: &mut Ui<'_>) -> Response {
        let response = ui.canvas(SWATCH, SWATCH).paint(|p| {
            let state = p.response();
            let inset = match (state.pressed(), state.hovered()) {
                (true, _) => 6.0,
                (false, true) => 3.0,
                (false, false) => 5.0,
            };
            let side = SWATCH - 2.0 * inset;
            p.rounded(Rect::new(inset, inset, side, side), side / 2.0, self.color);
            if self.selected {
                let ring = p.theme().foreground;
                let center = (SWATCH / 2.0, SWATCH / 2.0);
                p.circle(center, SWATCH / 2.0 - 1.0, 1.5, ring);
            }
        });
        if response.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        response
    }
}

const BASES: [(BaseColor, &str); 5] = [
    (BaseColor::Zinc, "Zinc"),
    (BaseColor::Slate, "Slate"),
    (BaseColor::Gray, "Gray"),
    (BaseColor::Neutral, "Neutral"),
    (BaseColor::Stone, "Stone"),
];

const APPEARANCES: [(Appearance, &str); 3] = [
    (Appearance::System, "System"),
    (Appearance::Light, "Light"),
    (Appearance::Dark, "Dark"),
];

struct Settings {
    appearance: Appearance,
    base: BaseColor,
    accent: usize,
    font_size: f64,
    radius: u32,
    compact: bool,
    name: String,
    notify: bool,
    sync: bool,
}

impl Settings {
    /// Light and dark themes from the current settings.
    fn themes(&self) -> (Theme, Theme) {
        let accent = Color::hex(ACCENTS[self.accent]);
        let size = self.font_size as f32;
        let tune = |base: Theme| {
            let theme = base.with_base_color(self.base).with_accent(accent);
            let theme = theme.with_font_size(size).with_radius(self.radius as f32);
            if self.compact { theme.compact() } else { theme }
        };
        (tune(Theme::light()), tune(Theme::dark()))
    }
}

impl App for Settings {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let mut retheme = false;
        ui.scroll().fill().p(24).gap(16).children(|ui| {
            ui.title("Theme");
            ui.card().children(|ui| {
                ui.heading("Appearance");
                if ui.select(&mut self.appearance, &APPEARANCES).changed() {
                    ui.set_appearance(self.appearance);
                }
            });
            ui.card().children(|ui| {
                ui.heading("Grays");
                retheme |= ui.select(&mut self.base, &BASES).changed();
            });
            ui.card().children(|ui| {
                ui.heading("Accent");
                ui.row().gap(8).children(|ui| {
                    for (i, rgb) in ACCENTS.into_iter().enumerate() {
                        let swatch = Swatch {
                            color: Color::hex(rgb),
                            selected: self.accent == i,
                        };
                        if ui.add(swatch).clicked() {
                            self.accent = i;
                            retheme = true;
                        }
                    }
                });
            });
            ui.card().children(|ui| {
                ui.heading("Font size");
                ui.row().w_fill().gap(12).children(|ui| {
                    let slider = ui.slider(&mut self.font_size, 12.0..=20.0);
                    retheme |= slider.step(1.0).changed();
                    ui.text(format_args!("{:.0}", self.font_size));
                });
            });
            ui.card().children(|ui| {
                ui.heading("Radius and density");
                ui.row().w_fill().gap(12).children(|ui| {
                    retheme |= ui.slider(&mut self.radius, 0..=16).changed();
                    ui.text(format_args!("{}", self.radius));
                });
                retheme |= ui.switch(&mut self.compact, "Compact").changed();
            });
            ui.card().children(|ui| {
                ui.heading("Preview");
                ui.text("Widgets read only theme tokens, so they all follow a new theme.")
                    .muted();
                ui.text_input(&mut self.name).placeholder("Name");
                ui.checkbox(&mut self.notify, "Notifications");
                ui.switch(&mut self.sync, "Sync automatically");
                ui.progress(0.6);
                ui.flow().gap(8).children(|ui| {
                    ui.button("Primary").primary();
                    ui.button("Default");
                    ui.button("Outline").outline();
                    ui.button("Danger").danger();
                    ui.badge("Badge").primary();
                });
            });
        });
        if retheme {
            let (light, dark) = self.themes();
            ui.set_themes(light, dark);
        }
    }
}

fn main() -> Result<(), cpui::Error> {
    let settings = Settings {
        appearance: Appearance::System,
        base: BaseColor::Zinc,
        accent: 0,
        font_size: 14.0,
        radius: 6,
        compact: false,
        name: String::new(),
        notify: true,
        sync: false,
    };
    let (light, dark) = settings.themes();
    let options = Options::new("Theme").size(520, 640).themes(light, dark);
    cpui::run(options, settings)
}
