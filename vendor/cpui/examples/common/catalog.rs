//! Widget catalog shared by the `catalog` example and snapshot tests.

#[path = "picture.rs"]
mod picture;

use cpui::{
    Align, App, Bitmap, Color, Date, Font, Frame, Gradient, IconName, Place, Rect, Shortcut, Side,
    Sort, SortDirection, Style, TableColumn, Time, ToastPosition, Ui,
};

cpui::actions! {
    enum Command {
        Undo = "catalog.undo",
    }
}

pub struct Catalog {
    /// The color the custom areas draw with, from the theme.
    ink: cpui::Color,
    /// Seconds the wave has played, the clock when it last ran, and whether it is playing.
    wave_time: f32,
    wave_seen: f32,
    wave_playing: bool,
    /// Which parts the dropdown menu's checked items show.
    menu_shown: [bool; 3],
    /// Changes when the cells of the custom area do.
    cells_version: u64,
    pub name: String,
    pub note: String,
    pub secret: String,
    pub query: String,
    pub sidebar: f32,
    pub agree: bool,
    pub notify: bool,
    pub plan: u8,
    pub volume: f64,
    pub seats: i32,
    pub fruit: usize,
    pub tab: usize,
    pub row: Option<usize>,
    pub rows: std::collections::BTreeSet<usize>,
    pub tasks: Vec<&'static str>,
    pub sort: Option<Sort>,
    pub folder: Option<u32>,
    pub overlay: bool,
    pub panel: Option<((f32, f32), (f32, f32))>,
    pub picture: Option<Bitmap>,
    pub layers: [bool; 3],
    pub price: (u32, u32),
    pub city: &'static str,
    pub day: Option<Date>,
    pub due: Option<Date>,
    pub page: u8,
    pub pager: usize,
    pub pager_many: usize,
    pub pager_simple: usize,
    pub pager_off: usize,
    pub view: usize,
    // One value per row that edits something, so rows do not share state.
    pub project: String,
    pub search: String,
    pub link: String,
    pub filter: String,
    pub fixed: String,
    pub code: String,
    pub sized: String,
    pub locked: String,
    pub short: String,
    pub email: String,
    pub color: Color,
    pub shade: Color,
    pub tag: Color,
    pub long_note: String,
    pub message: String,
    pub full_name: String,
    pub about: String,
    pub project_name: String,
    pub project_about: String,
    pub username: String,
    pub owner: String,
    pub updates: bool,
    pub beta: bool,
    pub theme: u8,
    pub tier: u8,
    pub density: u8,
    pub alignment: u8,
    pub sync: bool,
    pub offline: bool,
    pub backups: bool,
    pub rating: i32,
    pub opacity: f64,
    pub zoom: f64,
    pub level: f64,
    pub hours: (u32, u32),
    pub band: (u32, u32),
    pub span: (u32, u32),
    pub percent: u32,
    pub rate: f64,
    pub count: i32,
    pub limit: i32,
    pub unit: usize,
    pub format: usize,
    pub mode: usize,
    pub role: usize,
    pub origin: &'static str,
    pub town: &'static str,
    pub toasts: u32,
    pub goal: i32,
    pub pressed: [bool; 10],
    pub align: Option<u8>,
    pub layout: Option<u8>,
    pub marks: Vec<u8>,
    pub scale: Option<u8>,
    pub group_span: Option<u8>,
    pub appearance: u8,
    pub browse: u8,
    pub stops: Vec<&'static str>,
    pub labels: Vec<(String, String)>,
    pub label_values: Vec<String>,
    pub new_label: Option<String>,
    pub width: String,
    pub height: String,
    pub region: &'static str,
    pub start: Option<Date>,
    pub end: Option<Date>,
    pub expiry: Option<Date>,
    pub alarm: Option<Time>,
    pub shift: Option<Time>,
    pub frozen: Option<Time>,
    pub visit: Option<Date>,
    pub stay: Option<(Date, Date)>,
    pub period: Option<(Date, Date)>,
    pub pane: usize,
    pub step: usize,
    pub section: u8,
    pub area: u8,
    pub widths: Vec<f32>,
    pub split: f32,
    pub alert_open: bool,
    pub tags: Vec<&'static str>,
}

/// The tags the closable badges start with.
const TAGS: [&str; 3] = ["Design", "Urgent", "Q3"];

impl Catalog {
    pub fn new() -> Catalog {
        Catalog {
            ink: cpui::Color::hex(0x2563eb),
            wave_time: 0.0,
            wave_seen: 0.0,
            wave_playing: false,
            menu_shown: [true, false, true],
            cells_version: 0,
            name: String::new(),
            note: String::new(),
            secret: "hunter2".into(),
            query: "report".into(),
            sidebar: 140.0,
            agree: true,
            notify: false,
            plan: 1,
            volume: 40.0,
            seats: 3,
            fruit: 0,
            tab: 0,
            row: Some(1),
            rows: [0, 2].into(),
            tasks: vec!["Write the spec", "Review", "Ship"],
            sort: Some(Sort::ascending(0)),
            folder: Some(2),
            overlay: false,
            panel: None,
            picture: None,
            layers: [true, false, true],
            price: (200, 650),
            city: "",
            day: Date::new(2026, 3, 9),
            due: None,
            page: 0,
            pager: 3,
            pager_many: 3,
            pager_simple: 2,
            pager_off: 2,
            view: 0,
            project: String::new(),
            search: String::new(),
            link: String::new(),
            filter: "report".into(),
            fixed: "Read-only value".into(),
            code: String::new(),
            sized: String::new(),
            locked: "Disabled".into(),
            short: String::new(),
            email: String::new(),
            color: Color::hex(0x2563eb),
            shade: Color::hex(0x000000).alpha(0.5),
            tag: Color::hex(0x16a34a),
            long_note: String::new(),
            message: String::new(),
            full_name: String::new(),
            about: String::new(),
            project_name: String::new(),
            project_about: String::new(),
            username: String::new(),
            owner: String::new(),
            updates: true,
            beta: false,
            theme: 0,
            tier: 1,
            density: 0,
            alignment: 1,
            sync: true,
            offline: false,
            backups: true,
            rating: 3,
            opacity: 60.0,
            zoom: 75.0,
            level: 40.0,
            hours: (9, 17),
            band: (20, 60),
            span: (30, 70),
            percent: 100,
            rate: 1.25,
            count: 1,
            limit: 10,
            unit: 0,
            format: 0,
            mode: 1,
            role: 0,
            origin: "",
            town: "sh",
            toasts: 0,
            goal: 350,
            pressed: [
                false, true, false, true, false, false, false, true, false, true,
            ],
            align: Some(0),
            layout: Some(1),
            marks: vec![0],
            scale: Some(1),
            group_span: Some(1),
            appearance: 2,
            browse: 0,
            stops: vec!["sh", "hz"],
            labels: ["Bug", "Docs", "Performance"].map(|l| (l.to_lowercase(), l.to_owned())).into(),
            label_values: vec!["bug".to_owned()],
            new_label: None,
            width: "320".to_owned(),
            height: "200".to_owned(),
            region: "gz",
            start: Date::new(2026, 3, 12),
            end: Date::new(2026, 3, 12),
            expiry: Date::new(2026, 3, 9),
            alarm: Time::new(7, 30),
            shift: Time::new(9, 0),
            frozen: Time::new(12, 0),
            visit: Date::new(2026, 3, 9),
            stay: Date::new(2026, 3, 9).zip(Date::new(2026, 3, 13)),
            period: None,
            pane: 0,
            step: 1,
            section: 0,
            area: 0,
            widths: Vec::new(),
            split: 48.0,
            alert_open: true,
            tags: TAGS.to_vec(),
        }
    }
}

/// In logical pixels.
const LABEL_WIDTH: f32 = 220.0;

/// Width of the area a row's widget is laid out in, in logical pixels.
const CONTENT: f32 = 400.0;

/// Tags of the [`Ui::custom_area`] areas: a gradient, a waveform and a grid of cells.
const CUSTOM_TAG: u32 = 0;
const WAVE_TAG: u32 = 1;
const CELLS_TAG: u32 = 2;

/// A catalog row, as laid out in the last frame.
#[allow(dead_code)] // read by the snapshot tests
pub struct Shown {
    pub group: String,
    pub api: String,
    pub what: String,
    /// The widget's area in logical pixels.
    pub rect: Rect,
}

/// One row shown alone in the window, without its labels: a live example on the site.
#[allow(dead_code)] // used by the site's live examples
#[derive(Clone, Copy)]
pub struct Alone {
    /// Index of the row, in catalog order.
    pub row: usize,
    /// What the row draws, from where its layout starts. It is centered in the window.
    pub ink: Rect,
    /// Distance of the drawing from the top of the window; `None` centers it.
    pub top: Option<f32>,
}

thread_local! {
    /// The rows of the last frame, in order.
    pub static SHOWN: std::cell::RefCell<Vec<Shown>> = const { std::cell::RefCell::new(Vec::new()) };
    static GROUP: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// The row to show alone, and the index of the next row.
    static ALONE: std::cell::Cell<Option<(Alone, usize)>> = const { std::cell::Cell::new(None) };
}

fn row(ui: &mut Ui<'_>, api: &str, what: &str, show: impl FnOnce(&mut Ui<'_>)) {
    if let Some((alone, index)) = ALONE.get() {
        ALONE.set(Some((alone, index + 1)));
        if index == alone.row {
            let (width, height) = ui.window_size();
            let centered = |window: f32, ink: f32| ((window - ink) / 2.0).max(0.0);
            let x = centered(width, alone.ink.w) - alone.ink.x;
            let y = alone.top.unwrap_or_else(|| centered(height, alone.ink.h)) - alone.ink.y;
            // The layout starts on a whole logical pixel, as it did for the row's image: text
            // would round differently elsewhere.
            let area = Style::column().fill().pl(x.round().max(0.0)).pt(y.round().max(0.0));
            ui.container(area).children(|ui| {
                ui.column().w(CONTENT).children(show);
            });
        }
        return;
    }
    let t = ui.theme();
    // Equal-height columns: short widgets center on the labels, tall ones align at the top.
    let line = Style::row().w_fill().gap(24).py(12).items_stretch();
    ui.container(line).children(|ui| {
        ui.column().w(LABEL_WIDTH).gap(2).children(|ui| {
            ui.text(api).mono().text_sm();
            ui.text(what).text_sm().muted();
        });
        let content = ui.column().w(CONTENT).justify_center();
        let ((), content) = content.children_with_response(show);
        SHOWN.with_borrow_mut(|shown| {
            shown.push(Shown {
                group: GROUP.with_borrow(String::clone),
                api: api.to_owned(),
                what: what.to_owned(),
                rect: content.rect(),
            });
        });
    });
    ui.container(Style::default().w_fill().h(1).bg(t.border));
}

fn group(ui: &mut Ui<'_>, title: &str) {
    if ALONE.get().is_some() {
        return;
    }
    let t = ui.theme();
    GROUP.with_borrow_mut(|group| title.clone_into(group));
    ui.column().w_fill().pt(32).pb(8).children(|ui| {
        ui.heading(title);
    });
    ui.container(Style::default().w_fill().h(1).bg(t.border));
}

impl App for Catalog {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        SHOWN.with_borrow_mut(Vec::clear);
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().px(28).py(24).children(|ui| {
                ui.column().gap(6).children(|ui| {
                    ui.title("CPUI widget catalog");
                    ui.text("One widget per row; all drawn by CPUI on the CPU, with no native controls.")
                        .muted();
                });
                self.rows(ui);
            });
        });
    }

    fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        match tag {
            CUSTOM_TAG => {}
            WAVE_TAG => return self.paint_wave(frame, rect),
            CELLS_TAG => return self.paint_cells(frame, rect),
            _ => return,
        }
        // One column per pixel, so no banding.
        let steps = rect.w.ceil().max(2.0) as usize;
        for i in 0..steps {
            let t = i as f32 / (steps - 1) as f32;
            let color = cpui::Color::hex(0x2563eb).mix(cpui::Color::hex(0xdb2777), t);
            let cell = Rect::new(rect.x + i as f32, rect.y, 1.0, rect.h);
            frame.rect(cell.intersect(rect), color);
        }
    }
}

impl Catalog {
    /// Bars two pixels apart, as tall as two sines multiplied, one of them moving with time.
    fn paint_wave(&self, frame: &mut Frame<'_>, rect: Rect) {
        let bars = (rect.w / 2.0) as usize;
        for i in 0..bars {
            let x = i as f32 / bars as f32;
            let moving = (x * 9.0 - self.wave_time * 2.0).sin() * (x * 53.0).sin();
            let level = moving * (1.0 - (2.0 * x - 1.0).abs());
            let h = (level.abs() * rect.h).max(1.0);
            let bar = Rect::new(rect.x + i as f32 * 2.0, rect.y + (rect.h - h) / 2.0, 1.0, h);
            frame.rect(bar, self.ink);
        }
    }

    /// A grid of cells, each as strong as a number made from its place and the version.
    fn paint_cells(&self, frame: &mut Frame<'_>, rect: Rect) {
        let (size, gap) = (12.0, 2.0);
        let (columns, rows) = (
            ((rect.w + gap) / (size + gap)) as u64,
            ((rect.h + gap) / (size + gap)) as u64,
        );
        for row in 0..rows {
            for column in 0..columns {
                let seed = (row * columns + column + 1) * (self.cells_version * 2 + 1);
                let mixed = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                let mixed = (mixed ^ (mixed >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                let level = (mixed >> 61) as f32 / 7.0;
                let (x, y) = (column as f32 * (size + gap), row as f32 * (size + gap));
                let cell = Rect::new(rect.x + x, rect.y + y, size, size);
                frame.rounded(cell, 2.0, self.ink.alpha(0.08 + 0.92 * level));
            }
        }
    }
}

impl Catalog {
    /// Shows one row instead of the catalog.
    #[allow(dead_code)] // used by the site's live examples
    pub fn show_alone(&mut self, ui: &mut Ui<'_>, alone: Alone) {
        ALONE.set(Some((alone, 0)));
        self.rows(ui);
        ALONE.set(None);
    }

    fn rows(&mut self, ui: &mut Ui<'_>) {
        self.texts(ui);
        self.inputs(ui);
        self.forms(ui);
        self.data(ui);
        self.popups(ui);
        self.layout(ui);
        self.custom(ui);
    }

    fn texts(&mut self, ui: &mut Ui<'_>) {
        group(ui, "Text and display");
        row(
            ui,
            "ui.text",
            "Body text: selectable, wraps, truncates",
            |ui| {
                ui.text("Body text, composited on the CPU; only what changed is repainted.")
                    .selectable();
            },
        );
        row(ui, "ui.text", "Sizes", |ui| {
            ui.column().gap(4).children(|ui| {
                ui.text("Small text").text_sm();
                ui.text("Body text");
                ui.text("Large text").text_size(20);
            });
        });
        row(ui, "ui.text", "Weight and style", |ui| {
            ui.row().gap(16).children(|ui| {
                ui.text("Bold").font_bold();
                ui.text("Italic").italic();
                ui.text("Monospace").mono();
            });
        });
        row(ui, "ui.text", "Color", |ui| {
            let t = ui.theme();
            ui.row().gap(16).children(|ui| {
                ui.text("Muted").muted();
                ui.text("Accent").text_color(t.accent);
                ui.text("Danger").text_color(t.danger);
            });
        });
        row(ui, "ui.text", "Wrap", |ui| {
            ui.column().w(240).p(8).bordered().rounded_md().children(|ui| {
                ui.text("Text wraps at the width of its container unless it is truncated.");
            });
        });
        row(ui, "ui.text", "Truncate", |ui| {
            ui.column().w(240).p(8).bordered().rounded_md().children(|ui| {
                ui.text("One line that ends with an ellipsis when it does not fit.").truncate();
            });
        });
        row(ui, "ui.text", "Alignment", |ui| {
            ui.column().w(240).p(8).gap(4).bordered().rounded_md().children(|ui| {
                ui.text("Start").w_fill();
                ui.text("Center").w_fill().text_align(Align::Center);
                ui.text("End").w_fill().text_align(Align::End);
            });
        });
        row(ui, "ui.text", "CJK text", |ui| {
            ui.column().gap(4).children(|ui| {
                ui.text("正文文字，CPU 合成，只重绘改变的部分。");
                ui.text("中文与 English 混排，标点「挤压」、（括号）与折行；一行放不下时自动换到下一行。");
            });
        });
        row(
            ui,
            "ui.rich_text",
            "Styled runs, links and tags in one paragraph",
            |ui| {
                ui.rich_text(|t| {
                    t.text("Runs in ");
                    t.bold("bold");
                    t.text(", ");
                    t.italic("italic");
                    t.text(" and ");
                    t.code("code");
                    t.text(", with a ");
                    t.link("link", 0);
                    t.text(" and a ");
                    t.tag("#tag", 1);
                    t.text(", wrap and select as one paragraph.");
                })
                .selectable();
            },
        );
        row(ui, "ui.heading", "Section heading", |ui| {
            ui.heading("Heading");
        });
        row(ui, "ui.title", "Page title", |ui| {
            ui.title("Title");
        });
        row(ui, "ui.icon", "Built-in icons, in the text color", |ui| {
            ui.row().gap(12).children(|ui| {
                ui.icon(IconName::Folder);
                ui.icon(IconName::File);
                ui.icon(IconName::Check);
                ui.icon(IconName::Warning);
                ui.icon(IconName::Trash);
            });
        });
        row(ui, "ui.icon", "Sizes", |ui| {
            ui.row().gap(12).children(|ui| {
                ui.icon(IconName::Star).size(12);
                ui.icon(IconName::Star);
                ui.icon(IconName::Star).size(20);
                ui.icon(IconName::Star).size(24);
            });
        });
        row(ui, "ui.icon", "Color", |ui| {
            let t = ui.theme();
            ui.row().gap(12).children(|ui| {
                ui.icon(IconName::Success).text_color(t.success);
                ui.icon(IconName::Warning).text_color(t.warning);
                ui.icon(IconName::Error).text_color(t.danger);
                // Icons take the text color of their container.
                ui.row().gap(12).muted().children(|ui| {
                    ui.icon(IconName::Clock);
                    ui.icon(IconName::Lock);
                });
            });
        });
        row(ui, "ui.image", "Bitmap (RGBA or PNG)", |ui| {
            // Decode or build the bitmap once and keep it.
            let picture = self.picture.get_or_insert_with(picture::landscape);
            ui.image(picture).size(240, 160).alt("Hills at sunrise");
        });
        row(ui, "ui.image", "Sizes", |ui| {
            let picture = self.picture.get_or_insert_with(picture::landscape);
            ui.row().gap(12).items_end().children(|ui| {
                // The picture fills the size it is given: keep its proportions.
                ui.image(picture).size(150, 100);
                ui.image(picture).size(90, 60);
                ui.image(picture).size(48, 32);
            });
        });
        row(
            ui,
            "ui.avatar",
            "Avatar: a picture, or the initials of the name",
            |ui| {
                let picture = self.picture.get_or_insert_with(picture::landscape);
                ui.row().gap(12).children(|ui| {
                    ui.avatar("Ada Lovelace").image(picture);
                    // Without a picture, the initials.
                    ui.avatar("Grace Hopper");
                    ui.avatar("Linus");
                });
            },
        );
        row(ui, "ui.avatar", "Sizes", |ui| {
            ui.row().gap(12).children(|ui| {
                ui.avatar("Ada Lovelace").small();
                ui.avatar("Ada Lovelace");
                ui.avatar("Ada Lovelace").large();
                ui.avatar("Ada Lovelace").size(56);
            });
        });
        row(ui, "ui.avatar", "With a name", |ui| {
            ui.row().gap(10).children(|ui| {
                ui.avatar("Grace Hopper");
                ui.column().children(|ui| {
                    ui.text("Grace Hopper").font_medium();
                    ui.text("grace@example.com").text_sm().muted();
                });
            });
        });
        row(
            ui,
            "ui.avatar_group",
            "Avatar group: overlapping avatars",
            |ui| {
                let picture = self.picture.get_or_insert_with(picture::landscape);
                ui.avatar_group().children(|ui| {
                    ui.avatar("Ada Lovelace").image(picture);
                    ui.avatar("Grace Hopper");
                    ui.avatar("Alan Turing");
                });
            },
        );
        row(ui, "ui.avatar_group", "Counting the rest", |ui| {
            let people = [
                "Ada Lovelace",
                "Grace Hopper",
                "Alan Turing",
                "Edsger Dijkstra",
                "Barbara Liskov",
            ];
            // Three are shown; the other two become "+2".
            ui.avatar_group().max(3).children(|ui| {
                for name in people {
                    ui.avatar(name);
                }
            });
        });
        row(ui, "ui.badge", "Badge, five tones", |ui| {
            ui.row().gap(6).children(|ui| {
                ui.badge("Default");
                ui.badge("Primary").primary();
                ui.badge("Success").success();
                ui.badge("Warning").warning();
                ui.badge("Danger").danger();
            });
        });
        row(ui, "ui.badge", "With an icon", |ui| {
            ui.row().gap(6).children(|ui| {
                ui.badge("Starred").icon(IconName::Star);
                ui.badge("Passed").success().icon(IconName::Check);
                ui.badge("Conflict").danger().icon(IconName::Warning);
            });
        });
        row(ui, "ui.badge", "Closable", |ui| {
            ui.row().gap(6).children(|ui| {
                self.tags.retain(|tag| !ui.badge(tag).closable().closed());
                if self.tags.is_empty() && ui.button("Show again").clicked() {
                    self.tags = TAGS.to_vec();
                }
            });
        });
        row(ui, "ui.alert", "Alert", |ui| {
            ui.alert("Renamed 12 files. You can undo this.").success();
        });
        row(ui, "ui.alert", "Closable", |ui| {
            if self.alert_open {
                self.alert_open = !ui.alert("The upload finished.").success().closable().closed();
            } else {
                self.alert_open = ui.button("Show again").clicked();
            }
        });
        row(ui, "ui.alert", "Tones", |ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                ui.alert("Indexing runs in the background.");
                ui.alert("A new version is ready to install.").primary();
                ui.alert("All changes are saved.").success();
                ui.alert("The disk is almost full.").warning();
                ui.alert("The file could not be saved.").danger();
            });
        });
        row(ui, "ui.alert", "With a title", |ui| {
            ui.alert("Check your connection and try again.").title("Upload failed").danger();
        });
        row(ui, "ui.alert", "Custom icon", |ui| {
            ui.alert("Starred files stay at the top of the list.").icon(IconName::Star);
        });
        row(ui, "ui.kbd", "Keyboard shortcut", |ui| {
            ui.row().gap(6).children(|ui| {
                ui.kbd(Shortcut::command('k'));
                ui.kbd(Shortcut::command('s'));
            });
        });
        row(ui, "ui.kbd", "Modifiers", |ui| {
            ui.row().gap(6).children(|ui| {
                ui.kbd(Shortcut::command('z').shift());
                ui.kbd(Shortcut::command('n').alt());
            });
        });
        row(ui, "ui.kbd", "Any text", |ui| {
            ui.row().gap(6).children(|ui| {
                ui.kbd("Esc");
                ui.kbd("Tab");
                ui.kbd("?");
            });
        });
        row(ui, "ui.kbd", "In a sentence", |ui| {
            ui.row().gap(6).text_sm().muted().children(|ui| {
                ui.text("Search with");
                ui.kbd(Shortcut::command('k'));
            });
        });
        row(
            ui,
            "ui.skeleton",
            "Skeleton: stands in for content still loading",
            |ui| {
                ui.column().w(260).gap(8).children(|ui| {
                    ui.skeleton();
                    ui.skeleton().w(200);
                });
            },
        );
        row(ui, "ui.skeleton", "Shapes", |ui| {
            // A picture, a name and a line under it.
            ui.row().gap(12).children(|ui| {
                ui.skeleton().w(40).h(40).rounded_full();
                ui.column().gap(8).children(|ui| {
                    ui.skeleton().w(180);
                    ui.skeleton().w(120).h(12);
                });
            });
        });
        row(ui, "ui.skeleton", "A card", |ui| {
            ui.card().w(260).children(|ui| {
                ui.skeleton().h(96);
                ui.skeleton().w(160);
                ui.skeleton().w(100).h(12);
            });
        });
        row(ui, "ui.spinner", "Loading", |ui| {
            ui.row().gap(8).children(|ui| {
                ui.spinner();
                ui.text("Loading…").muted();
            });
        });
        row(ui, "ui.spinner", "Sizes", |ui| {
            ui.row().gap(12).children(|ui| {
                ui.spinner().size(12);
                ui.spinner();
                ui.spinner().size(24);
            });
        });
        row(ui, "ui.progress", "Progress bar", |ui| {
            ui.progress(0.62);
        });
        row(ui, "ui.progress", "Fixed width", |ui| {
            ui.progress(0.3).w(160);
        });
        row(ui, "ui.progress", "Of unknown length", |ui| {
            ui.progress(None);
        });
        row(ui, "ui.progress", "With a label", |ui| {
            ui.row().w_fill().gap(12).children(|ui| {
                ui.progress(0.62);
                ui.text("62%").text_sm().muted();
            });
        });
        row(ui, "ui.empty", "Empty state", |ui| {
            ui.empty("No files yet")
                .icon(IconName::Folder)
                .description("Drop files on the window.");
        });
        row(ui, "ui.empty", "Title only", |ui| {
            ui.empty("No results");
        });
        row(ui, "ui.empty", "With an action", |ui| {
            ui.empty("No projects")
                .description("Create one to get started.")
                .children(|ui| {
                    ui.button("New project").primary();
                });
        });
    }

    fn inputs(&mut self, ui: &mut Ui<'_>) {
        group(ui, "Inputs and controls");
        row(ui, "ui.button", "Six variants, three sizes, icons", |ui| {
            ui.row().gap(8).children(|ui| {
                ui.button("Cancel");
                ui.button("Save").primary();
            });
        });
        row(ui, "ui.button", "Variants", |ui| {
            ui.column().gap(8).children(|ui| {
                ui.button("Primary").primary();
                ui.button("Default");
                ui.button("Outline").outline();
                ui.button("Ghost").ghost();
                ui.button("Delete").danger();
                ui.button("Link").link();
            });
        });
        row(ui, "ui.button", "Sizes", |ui| {
            ui.row().gap(8).children(|ui| {
                ui.button("Small").small();
                ui.button("Default");
                ui.button("Large").large();
            });
        });
        row(ui, "ui.button", "With an icon", |ui| {
            ui.row().gap(8).children(|ui| {
                ui.button("New").icon(IconName::Plus);
                ui.button("Next").icon_end(IconName::ChevronRight);
                // The text stays the accessible name; say it in a tooltip too.
                ui.button("Refresh").icon(IconName::Refresh).icon_only().tooltip("Refresh");
            });
        });
        row(ui, "ui.button", "Loading", |ui| {
            ui.row().gap(8).children(|ui| {
                ui.button("Saving").primary().loading(true);
                ui.button("Loading").outline().loading(true);
            });
        });
        row(ui, "ui.button", "Disabled", |ui| {
            ui.row().gap(8).children(|ui| {
                ui.button("Save").primary().disabled(true);
                ui.button("Cancel").disabled(true);
                ui.button("Delete").outline().disabled(true);
            });
        });
        row(ui, "ui.button", "Full width", |ui| {
            ui.button("Continue").primary().w_fill();
        });
        row(ui, "ui.toggle", "Stays pressed", |ui| {
            ui.toggle(&mut self.pressed[0], "Bold");
        });
        row(ui, "ui.toggle", "Outline", |ui| {
            ui.toggle(&mut self.pressed[1], "Pinned").outline();
        });
        row(ui, "ui.toggle", "With an icon", |ui| {
            ui.toggle(&mut self.pressed[2], "Starred").icon(IconName::Star);
        });
        row(ui, "ui.toggle", "Icon only", |ui| {
            // A tooltip names what the icon alone does not.
            ui.row().gap(4).children(|ui| {
                let [_, _, _, star, lock, hide, ..] = &mut self.pressed;
                ui.toggle(star, "Star").icon(IconName::Star).icon_only().tooltip("Star");
                ui.toggle(lock, "Lock").icon(IconName::Lock).icon_only().tooltip("Lock");
                ui.toggle(hide, "Hide").icon(IconName::EyeOff).icon_only().tooltip("Hide");
            });
        });
        row(ui, "ui.toggle", "Sizes", |ui| {
            ui.row().gap(8).children(|ui| {
                ui.toggle(&mut self.pressed[6], "Small").small();
                ui.toggle(&mut self.pressed[7], "Default");
                ui.toggle(&mut self.pressed[8], "Large").large();
            });
        });
        row(ui, "ui.toggle", "Disabled", |ui| {
            ui.toggle(&mut self.pressed[9], "Synced").disabled(true);
        });
        row(ui, "ui.toggle_group", "One of a few", |ui| {
            // Pressing the pressed one again leaves none.
            ui.toggle_group(&mut self.align).children(|group| {
                group.item(0, "Left");
                group.item(1, "Center");
                group.item(2, "Right");
            });
        });
        row(ui, "ui.toggle_group", "With icons", |ui| {
            ui.toggle_group(&mut self.layout).children(|group| {
                group.item(0, "List").icon(IconName::List);
                group.item(1, "Images").icon(IconName::Image);
                group.item(2, "Files").icon(IconName::File);
            });
        });
        row(ui, "ui.toggle_group", "Outline", |ui| {
            ui.toggle_group(&mut self.group_span).outline().children(|group| {
                group.item(0, "Day");
                group.item(1, "Week");
                group.item(2, "Month");
            });
        });
        row(ui, "ui.segmented", "Exactly one", |ui| {
            ui.segmented(&mut self.appearance).aria_label("Appearance").children(|group| {
                group.item(0, "Light");
                group.item(1, "Dark");
                group.item(2, "System");
            });
        });
        row(ui, "ui.segmented", "Icons, small", |ui| {
            ui.segmented(&mut self.browse).small().aria_label("View").children(|group| {
                group.item(0, "List").icon(IconName::List).icon_only().tooltip("List");
                group.item(1, "Images").icon(IconName::Image).icon_only().tooltip("Images");
                let files = group.item(2, "Files").icon(IconName::File).icon_only();
                files.tooltip("Files").badge(3);
            });
        });
        row(ui, "ui.multi_toggle_group", "Several at once", |ui| {
            ui.multi_toggle_group(&mut self.marks).children(|group| {
                group.item(0, "Star").icon(IconName::Star).icon_only().tooltip("Star");
                group.item(1, "Like").icon(IconName::Heart).icon_only().tooltip("Like");
                group.item(2, "Lock").icon(IconName::Lock).icon_only().tooltip("Lock");
            });
        });
        row(ui, "ui.toggle_group", "Sizes", |ui| {
            ui.column().gap(8).children(|ui| {
                ui.toggle_group(&mut self.scale).small().children(|group| {
                    group.item(0, "50%");
                    group.item(1, "100%");
                    group.item(2, "200%");
                });
                ui.toggle_group(&mut self.scale).large().children(|group| {
                    group.item(0, "50%");
                    group.item(1, "100%");
                    group.item(2, "200%");
                });
            });
        });
        row(ui, "ui.checkbox", "Checkbox, can be indeterminate", |ui| {
            ui.checkbox(&mut self.agree, "I have read and accept the terms");
        });
        row(ui, "ui.checkbox", "Indeterminate", |ui| {
            ui.column().gap(8).children(|ui| {
                // A parent box is indeterminate while only some of its children are on.
                let on = self.layers.iter().filter(|on| **on).count();
                let mut all = on == self.layers.len();
                let some = on > 0 && !all;
                let parent = ui.checkbox(&mut all, "All layers").indeterminate(some);
                if parent.changed() {
                    self.layers.fill(all);
                }
                // Under the parent's label: past its box and the gap.
                ui.column().gap(8).pl(24).children(|ui| {
                    ui.checkbox(&mut self.layers[0], "Background");
                    ui.checkbox(&mut self.layers[1], "Text");
                    ui.checkbox(&mut self.layers[2], "Notes");
                });
            });
        });
        row(ui, "ui.checkbox", "Disabled", |ui| {
            ui.column().gap(8).children(|ui| {
                ui.checkbox(&mut self.updates, "Checked").disabled(true);
                ui.checkbox(&mut self.beta, "Unchecked").disabled(true);
            });
        });
        row(ui, "ui.radio", "Radio", |ui| {
            ui.row().gap(16).children(|ui| {
                ui.radio(&mut self.plan, 0, "Free");
                ui.radio(&mut self.plan, 1, "Pro");
                ui.radio(&mut self.plan, 2, "Team");
            });
        });
        row(ui, "ui.radio", "Vertical group", |ui| {
            ui.column().gap(8).children(|ui| {
                ui.radio(&mut self.theme, 0, "System");
                ui.radio(&mut self.theme, 1, "Light");
                ui.radio(&mut self.theme, 2, "Dark");
            });
        });
        row(ui, "ui.radio_group", "Radio group", |ui| {
            ui.radio_group(&mut self.density).aria_label("Density").children(|group| {
                group.item(0, "Comfortable");
                group.item(1, "Compact");
            });
        });
        row(ui, "ui.radio_group", "Horizontal", |ui| {
            let group = ui.radio_group(&mut self.alignment).horizontal();
            group.aria_label("Alignment").children(|group| {
                group.item(0, "Left");
                group.item(1, "Center");
                group.item(2, "Right");
            });
        });
        row(ui, "ui.radio", "Disabled", |ui| {
            // Disabling a container disables everything in it.
            ui.row().gap(16).disabled(true).children(|ui| {
                ui.radio(&mut self.tier, 0, "Free");
                ui.radio(&mut self.tier, 1, "Pro");
                ui.radio(&mut self.tier, 2, "Team");
            });
        });
        row(ui, "ui.switch", "Switch", |ui| {
            ui.switch(&mut self.notify, "Notifications");
        });
        row(ui, "ui.switch", "Disabled", |ui| {
            ui.column().gap(8).children(|ui| {
                ui.switch(&mut self.sync, "On").disabled(true);
                ui.switch(&mut self.offline, "Off").disabled(true);
            });
        });
        row(ui, "ui.slider", "Slider", |ui| {
            ui.slider(&mut self.volume, 0.0..=100.0).step(1.0);
        });
        row(ui, "ui.slider", "Integer values", |ui| {
            // An integer slider stops at whole numbers.
            ui.slider(&mut self.rating, 0..=10);
        });
        row(ui, "ui.slider", "Fixed width", |ui| {
            ui.slider(&mut self.opacity, 0.0..=100.0).w(160);
        });
        row(ui, "ui.slider", "With the value shown", |ui| {
            ui.row().w_fill().gap(12).children(|ui| {
                ui.slider(&mut self.zoom, 0.0..=100.0).step(5.0);
                ui.text(format_args!("{}%", self.zoom)).mono().w(40);
            });
        });
        row(ui, "ui.slider", "Disabled", |ui| {
            ui.slider(&mut self.level, 0.0..=100.0).disabled(true);
        });
        row(ui, "ui.range_slider", "Two thumbs pick a range", |ui| {
            ui.range_slider(&mut self.price.0, &mut self.price.1, 0..=1000).step(50);
        });
        row(ui, "ui.range_slider", "With the range shown", |ui| {
            ui.column().w_fill().gap(4).children(|ui| {
                ui.range_slider(&mut self.hours.0, &mut self.hours.1, 0..=24);
                let (from, to) = self.hours;
                ui.text(format_args!("{from}:00 to {to}:00")).text_sm().muted();
            });
        });
        row(ui, "ui.range_slider", "Fixed width", |ui| {
            ui.range_slider(&mut self.band.0, &mut self.band.1, 0..=100).w(200);
        });
        row(ui, "ui.range_slider", "Disabled", |ui| {
            ui.range_slider(&mut self.span.0, &mut self.span.1, 0..=100).disabled(true);
        });
        row(
            ui,
            "ui.color_picker",
            "Color picker: a button that opens a panel",
            |ui| {
                ui.color_picker(&mut self.color);
            },
        );
        row(ui, "ui.color_picker", "With opacity", |ui| {
            ui.color_picker(&mut self.shade).alpha();
        });
        row(ui, "ui.color_picker", "Presets", |ui| {
            let presets = [
                Color::hex(0x18181b),
                Color::hex(0xdc2626),
                Color::hex(0xd97706),
                Color::hex(0x16a34a),
                Color::hex(0x2563eb),
                Color::hex(0x7c3aed),
            ];
            ui.color_picker(&mut self.tag).presets(&presets);
        });
        row(ui, "ui.color_picker", "Using the color", |ui| {
            ui.row().gap(12).children(|ui| {
                ui.color_picker(&mut self.color);
                ui.container(Style::default().w(96).h(32).rounded(6).bg(self.color));
            });
        });
        row(
            ui,
            "ui.number_input",
            "Number input, steps by its type",
            |ui| {
                ui.number_input(&mut self.seats, 1..=99).w(120);
            },
        );
        row(ui, "ui.number_input", "Step", |ui| {
            ui.number_input(&mut self.percent, 10..=400).step(10).w(120);
        });
        row(ui, "ui.number_input", "Decimals", |ui| {
            ui.number_input(&mut self.rate, 0.0..=10.0).step(0.25).decimals(2).w(120);
        });
        row(ui, "ui.number_input", "Where the buttons sit", |ui| {
            ui.column().gap(8).children(|ui| {
                ui.number_input(&mut self.count, 1..=9).w(64);
                ui.number_input(&mut self.count, 1..=9).w(64).steppers_start();
                ui.number_input(&mut self.count, 1..=9).w(64).steppers_around();
            });
        });
        row(ui, "ui.number_input", "Sizes", |ui| {
            ui.column().gap(8).children(|ui| {
                ui.number_input(&mut self.count, 1..=9).small().w(48);
                ui.number_input(&mut self.count, 1..=9).w(48);
                ui.number_input(&mut self.count, 1..=9).large().w(48);
            });
        });
        row(ui, "ui.number_input", "Disabled", |ui| {
            ui.number_input(&mut self.limit, 1..=99).w(120).disabled(true);
        });
        row(
            ui,
            "ui.text_input",
            "Single line, with icon, password and multiline",
            |ui| {
                ui.text_input(&mut self.name);
            },
        );
        row(ui, "ui.text_input", "Placeholder", |ui| {
            ui.text_input(&mut self.project).placeholder("Project name");
        });
        row(ui, "ui.text_input", "With an icon", |ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                ui.text_input(&mut self.search).placeholder("Search").icon(IconName::Search);
                ui.text_input(&mut self.link)
                    .placeholder("example.com")
                    .icon_end(IconName::ExternalLink);
            });
        });
        row(ui, "ui.text_input", "Clearable", |ui| {
            // The clear button shows while there is text.
            ui.text_input(&mut self.filter).placeholder("Filter").clearable();
        });
        row(ui, "ui.text_input", "Password", |ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                ui.text_input(&mut self.secret).placeholder("Password").password();
                // With a button that shows what was typed.
                ui.text_input(&mut self.secret).placeholder("Password").password().revealable();
            });
        });
        row(ui, "ui.text_input", "Multiline", |ui| {
            ui.text_input(&mut self.note).placeholder("Enter adds a line").multiline(3);
        });
        row(ui, "ui.text_input", "Read-only", |ui| {
            // The text can be selected and copied, not edited.
            ui.text_input(&mut self.fixed).read_only();
        });
        row(ui, "ui.text_input", "Maximum length", |ui| {
            ui.text_input(&mut self.code).placeholder("Up to 6 characters").max_length(6);
        });
        row(ui, "ui.text_input", "Sizes", |ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                ui.text_input(&mut self.sized).placeholder("Small").small();
                ui.text_input(&mut self.sized).placeholder("Default");
                ui.text_input(&mut self.sized).placeholder("Large").large();
            });
        });
        row(ui, "ui.text_input", "Fixed width", |ui| {
            ui.text_input(&mut self.short).placeholder("160 wide").w(160);
        });
        row(ui, "ui.text_input", "Disabled", |ui| {
            ui.text_input(&mut self.locked).disabled(true);
        });
        row(
            ui,
            "ui.textarea",
            "Text area: several lines of text",
            |ui| {
                ui.textarea(&mut self.note).placeholder("Enter adds a line");
            },
        );
        row(ui, "ui.textarea", "Rows", |ui| {
            ui.textarea(&mut self.long_note).placeholder("Six rows").multiline(6);
        });
        row(ui, "ui.textarea", "In a field", |ui| {
            ui.field("Message").description("Up to 200 characters.").children(|ui| {
                ui.textarea(&mut self.message).max_length(200);
            });
        });
        row(ui, "ui.select", "Select", |ui| {
            let fruits = [(0, "Apple"), (1, "Banana"), (2, "Orange")];
            ui.select(&mut self.fruit, &fruits).w(160);
        });
        row(ui, "ui.select", "Sizes", |ui| {
            let units = [(0, "Pixels"), (1, "Points"), (2, "Percent")];
            ui.row().gap(8).children(|ui| {
                ui.select(&mut self.unit, &units).small();
                ui.select(&mut self.unit, &units);
                ui.select(&mut self.unit, &units).large();
            });
        });
        row(ui, "ui.select", "Full width", |ui| {
            // Without a width, a select is as wide as its longest option.
            let formats = [(0, "PNG"), (1, "JPEG"), (2, "PDF")];
            ui.select(&mut self.format, &formats).w_fill();
        });
        row(ui, "ui.select", "Disabled", |ui| {
            let modes = [(0, "Automatic"), (1, "Manual")];
            ui.select(&mut self.mode, &modes).disabled(true);
        });
        row(ui, "ui.combobox", "Type to filter", |ui| {
            let cities = [
                ("bj", "Beijing"),
                ("sh", "Shanghai"),
                ("gz", "Guangzhou"),
                ("sz", "Shenzhen"),
                ("hz", "Hangzhou"),
            ];
            ui.combobox(&mut self.city, &cities).placeholder("Select a city").w(200);
        });
        row(ui, "ui.multi_combobox", "Several options", |ui| {
            let cities = [
                ("bj", "Beijing"),
                ("sh", "Shanghai"),
                ("gz", "Guangzhou"),
                ("sz", "Shenzhen"),
                ("hz", "Hangzhou"),
            ];
            ui.multi_combobox(&mut self.stops, &cities).placeholder("Add cities").w(280);
        });
        row(ui, "ui.multi_combobox", "Creating options", |ui| {
            ui.multi_combobox(&mut self.label_values, &self.labels)
                .placeholder("Add labels")
                .creatable(&mut self.new_label)
                .w(280);
            if let Some(label) = self.new_label.take() {
                self.labels.push((label.to_lowercase(), label.clone()));
                self.label_values.push(label.to_lowercase());
            }
        });
        row(ui, "ui.combobox", "Sizes", |ui| {
            let cities = [("bj", "Beijing"), ("sh", "Shanghai"), ("gz", "Guangzhou")];
            ui.row().gap(8).children(|ui| {
                ui.combobox(&mut self.origin, &cities).placeholder("Small").small();
                ui.combobox(&mut self.origin, &cities).placeholder("Default");
                ui.combobox(&mut self.origin, &cities).placeholder("Large").large();
            });
        });
        row(ui, "ui.combobox", "Full width", |ui| {
            let cities = [("bj", "Beijing"), ("sh", "Shanghai"), ("gz", "Guangzhou")];
            ui.combobox(&mut self.town, &cities).w_fill();
        });
        row(ui, "ui.combobox", "Disabled", |ui| {
            let cities = [("bj", "Beijing"), ("sh", "Shanghai"), ("gz", "Guangzhou")];
            ui.combobox(&mut self.region, &cities).disabled(true);
        });
        row(ui, "ui.date_picker", "Date picker", |ui| {
            ui.date_picker(&mut self.due).placeholder("Pick a date");
        });
        row(ui, "ui.date_picker", "Earliest and latest day", |ui| {
            let today = Date::new(2026, 3, 9).expect("a real date");
            // Days outside the next two weeks cannot be chosen.
            ui.date_picker(&mut self.start).min(today).max(today.add_days(14));
        });
        row(ui, "ui.date_picker", "Full width", |ui| {
            ui.date_picker(&mut self.end).w_fill();
        });
        row(ui, "ui.date_picker", "Disabled", |ui| {
            ui.date_picker(&mut self.expiry).disabled(true);
        });
        row(ui, "ui.calendar", "Calendar", |ui| {
            ui.calendar(&mut self.day);
        });
        row(ui, "ui.calendar", "Earliest and latest day", |ui| {
            let today = Date::new(2026, 3, 9).expect("a real date");
            // Days outside the next two weeks are dimmed and cannot be chosen.
            ui.calendar(&mut self.visit).min(today).max(today.add_days(14));
        });
        row(ui, "ui.calendar_range", "Range of days", |ui| {
            // The first click chooses one end, the second the other.
            ui.calendar_range(&mut self.stay);
        });
        row(ui, "ui.date_range_picker", "Range of days", |ui| {
            ui.date_range_picker(&mut self.period);
        });
        row(ui, "ui.time_input", "Time input", |ui| {
            ui.time_input(&mut self.alarm);
        });
        row(ui, "ui.time_input", "Earliest and latest time", |ui| {
            // Times outside working hours become the nearest one inside.
            ui.time_input(&mut self.shift)
                .min(Time::new(9, 0).expect("a real time"))
                .max(Time::new(17, 0).expect("a real time"));
        });
        row(ui, "ui.time_input", "Disabled", |ui| {
            ui.time_input(&mut self.frozen).disabled(true);
        });
        row(ui, "ui.tabs", "Tabs, two styles", |ui| {
            let tabs = [(0, "Overview"), (1, "Settings"), (2, "About")];
            ui.tabs(&mut self.tab, &tabs);
        });
        row(ui, "ui.tabs", "Line style", |ui| {
            let tabs = [(0, "Overview"), (1, "Settings"), (2, "About")];
            ui.tabs(&mut self.view, &tabs).line();
        });
        row(ui, "ui.tabs", "With the page below", |ui| {
            let tabs = [(0, "Overview"), (1, "Settings")];
            ui.column().w_fill().gap(12).children(|ui| {
                ui.tabs(&mut self.pane, &tabs).line();
                match self.pane {
                    0 => ui.text("The overview page.").muted(),
                    _ => ui.text("The settings page.").muted(),
                };
            });
        });
        row(ui, "ui.tabs", "Disabled", |ui| {
            let tabs = [(0, "Day"), (1, "Week"), (2, "Month")];
            ui.tabs(&mut self.step, &tabs).disabled(true);
        });
        row(ui, "ui.sidebar_item", "Sidebar navigation item", |ui| {
            ui.column().w(200).p(8).gap(2).bordered().rounded_md().children(|ui| {
                ui.sidebar_label("Mail");
                ui.sidebar_item(&mut self.page, 0, "Inbox").icon(IconName::Mail);
                ui.sidebar_item(&mut self.page, 1, "Archive").icon(IconName::Folder);
                ui.sidebar_item(&mut self.page, 2, "Settings").icon(IconName::Settings);
            });
        });
        row(ui, "ui.sidebar_item", "With a badge", |ui| {
            ui.column().w(200).p(8).gap(2).bordered().rounded_md().children(|ui| {
                ui.sidebar_item(&mut self.section, 0, "Inbox").icon(IconName::Mail).badge(12);
                ui.sidebar_item(&mut self.section, 1, "Updates")
                    .icon(IconName::Bell)
                    .badge("New");
            });
        });
        row(ui, "ui.sidebar_item", "Disabled", |ui| {
            ui.column().w(200).p(8).gap(2).bordered().rounded_md().children(|ui| {
                ui.sidebar_item(&mut self.area, 0, "Files").icon(IconName::Folder);
                ui.sidebar_item(&mut self.area, 1, "Trash").icon(IconName::Trash).disabled(true);
            });
        });
        row(ui, "ui.collapsible", "Collapsible group", |ui| {
            ui.collapsible("Advanced options").default_open(true).children(|ui| {
                ui.text("The content is not built while collapsed.").text_sm().muted();
            });
        });
        row(ui, "ui.collapsible", "Closed until clicked", |ui| {
            ui.collapsible("Details").children(|ui| {
                ui.text("Shown after a click on the title.").text_sm().muted();
            });
        });
        row(ui, "ui.accordion", "One section open at a time", |ui| {
            ui.column().w(320).children(|ui| {
                ui.accordion().default_open(0).children(|a| {
                    a.item("Is it free?").children(|ui| {
                        ui.text("Yes, under the Apache 2.0 license.").muted();
                    });
                    a.item("Does it need a GPU?").children(|ui| {
                        ui.text("No. Everything is drawn on the CPU.").muted();
                    });
                    a.item("Which platforms?").children(|ui| {
                        ui.text("macOS, Windows and Linux.").muted();
                    });
                });
            });
        });
        row(ui, "ui.accordion", "Several open at once", |ui| {
            ui.column().w(320).children(|ui| {
                ui.accordion().multiple().default_open(1).children(|a| {
                    a.item("Appearance").children(|ui| {
                        ui.text("Follows the system.").muted();
                    });
                    a.item("Language").children(|ui| {
                        ui.text("English").muted();
                    });
                });
            });
        });
    }

    fn forms(&mut self, ui: &mut Ui<'_>) {
        group(ui, "Forms");
        row(ui, "ui.field", "Field: a label over a control", |ui| {
            ui.field("Full name").children(|ui| {
                ui.text_input(&mut self.full_name).placeholder("Jane Doe");
            });
        });
        row(ui, "ui.field", "Required, with an error", |ui| {
            // The error shows until the value is one you accept.
            let invalid = !self.email.contains('@');
            let field = ui.field("Email").required();
            let field = field.when(invalid, |f| f.error("Enter an email address."));
            field.children(|ui| {
                ui.text_input(&mut self.email).placeholder("name@example.com");
            });
        });
        row(ui, "ui.field", "With a description", |ui| {
            ui.field("Username").description("Letters, digits and dashes.").children(|ui| {
                ui.text_input(&mut self.username);
            });
        });
        row(ui, "ui.field", "Any control", |ui| {
            let roles = [(0, "Viewer"), (1, "Editor"), (2, "Owner")];
            ui.column().w_fill().gap(16).children(|ui| {
                ui.field("Role").children(|ui| {
                    ui.select(&mut self.role, &roles).w_fill();
                });
                ui.field("Seats").description("From 1 to 99.").children(|ui| {
                    ui.number_input(&mut self.seats, 1..=99).w(120);
                });
                ui.field("About").children(|ui| {
                    ui.text_input(&mut self.about).placeholder("A few words").multiline(3);
                });
                ui.field("Updates").children(|ui| {
                    ui.switch(&mut self.updates, "Email me about new versions");
                });
            });
        });
        row(ui, "ui.field", "Several fields and a submit button", |ui| {
            ui.column().w_fill().gap(16).children(|ui| {
                ui.field("Project").required().children(|ui| {
                    ui.text_input(&mut self.project_name).placeholder("my-app");
                });
                ui.field("Description")
                    .description("Shown on the project page.")
                    .children(|ui| {
                        ui.text_input(&mut self.project_about);
                    });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    ui.button("Cancel").outline();
                    // Nothing to send without the required field.
                    ui.button("Create").primary().disabled(self.project_name.is_empty());
                });
            });
        });
        row(ui, "ui.form", "Form with aligned labels", |ui| {
            ui.form().children(|ui| {
                ui.field("Name").children(|ui| {
                    ui.text_input(&mut self.name).placeholder("Jane Doe");
                });
                ui.field("Seats").children(|ui| {
                    ui.number_input(&mut self.seats, 1..=99).w(120);
                });
            });
        });
        row(ui, "ui.form", "Different controls", |ui| {
            let roles = [(0, "Viewer"), (1, "Editor"), (2, "Owner")];
            ui.form().children(|ui| {
                ui.field("Owner").required().children(|ui| {
                    ui.text_input(&mut self.owner);
                });
                ui.field("Role").children(|ui| {
                    ui.select(&mut self.role, &roles);
                });
                ui.field("Backups").description("Once a day.").children(|ui| {
                    ui.switch(&mut self.backups, "Enabled");
                });
            });
        });
    }

    fn data(&mut self, ui: &mut Ui<'_>) {
        group(ui, "Data");
        row(
            ui,
            "ui.list",
            "Virtual list: builds only the visible rows",
            |ui| {
                ui.list(1000).row_height(24).h(120).bordered().rounded_md().show(|ui, i| {
                    ui.row().px(10).h_fill().children(|ui| {
                        ui.text(format_args!("Row {i} of 1000")).text_sm();
                    });
                });
            },
        );
        row(ui, "ui.reorderable", "Drag, or Alt with an arrow", |ui| {
            ui.reorderable(&mut self.tasks, |task| *task)
                .w_fill()
                .gap(4)
                .show(|ui, task, _| {
                    ui.row().w_fill().px(10).py(6).gap(8).bordered().rounded_md().children(|ui| {
                        let muted = ui.theme().muted_foreground;
                        ui.icon(IconName::GripVertical).text_color(muted);
                        ui.text(*task);
                    });
                });
        });
        row(ui, "ui.list", "Rows with several widgets", |ui| {
            ui.list(1000).row_height(32).h(128).show(|ui, i| {
                ui.row().w_fill().px(8).gap(8).children(|ui| {
                    ui.icon(IconName::File);
                    ui.text(format_args!("File {i}"));
                    ui.spacer();
                    ui.text(format_args!("{} KB", 4 + i)).text_sm().muted();
                });
            });
        });
        row(
            ui,
            "ui.table",
            "Table: multi-select, sorting, resizable columns, arrow keys",
            |ui| {
                let columns = [
                    TableColumn::new("File"),
                    TableColumn::new("Type"),
                    TableColumn::new("Size").w(84),
                ];
                ui.table(&columns, 50).h(130).show(|row, i| {
                    row.text(format_args!("report-{i:02}.pdf"));
                    row.text("PDF").muted();
                    row.text(format_args!("{} KB", 120 + i * 7)).mono();
                });
            },
        );
        row(ui, "ui.table", "Single selection", |ui| {
            let columns = [TableColumn::new("File"), TableColumn::new("Size").w(84)];
            // A click or the arrow keys choose a row.
            ui.table(&columns, 50).h(130).selected(&mut self.row).show(|row, i| {
                row.text(format_args!("report-{i:02}.pdf"));
                row.text(format_args!("{} KB", 120 + i * 7)).mono();
            });
        });
        row(ui, "ui.table", "Multiple selection", |ui| {
            let columns = [TableColumn::new("File"), TableColumn::new("Size").w(84)];
            // Command or Shift with a click adds rows.
            ui.table(&columns, 50).h(130).selection(&mut self.rows).show(|row, i| {
                row.text(format_args!("report-{i:02}.pdf"));
                row.text(format_args!("{} KB", 120 + i * 7)).mono();
            });
        });
        row(ui, "ui.table", "Sorting", |ui| {
            let columns = [
                TableColumn::new("File").sortable(),
                TableColumn::new("Size").w(84).sortable(),
            ];
            // The table shows the sort; the application orders its rows.
            let descending = self.sort.is_some_and(|s| s.direction == SortDirection::Descending);
            ui.table(&columns, 50).h(130).sort(&mut self.sort).show(|row, i| {
                let i = if descending { 49 - i } else { i };
                row.text(format_args!("report-{i:02}.pdf"));
                row.text(format_args!("{} KB", 120 + i * 7)).mono();
            });
        });
        row(ui, "ui.table", "Resizable columns", |ui| {
            let columns = [
                TableColumn::new("File").w(200).resizable(),
                TableColumn::new("Type").w(80).resizable(),
                TableColumn::new("Size"),
            ];
            // Drag the edge of a header; keep `widths` to restore them later.
            ui.table(&columns, 50).h(130).column_widths(&mut self.widths).show(|row, i| {
                row.text(format_args!("report-{i:02}.pdf"));
                row.text("PDF").muted();
                row.text(format_args!("{} KB", 120 + i * 7)).mono();
            });
        });
        row(ui, "ui.table", "Column alignment", |ui| {
            let columns = [
                TableColumn::new("Start"),
                TableColumn::new("Center").align(Align::Center),
                TableColumn::new("End").align(Align::End),
            ];
            ui.table(&columns, 3).h(130).show(|row, i| {
                row.text(format_args!("Row {i}"));
                row.text("PDF").muted();
                row.text(format_args!("{} KB", 120 + i * 7)).mono();
            });
        });
        row(ui, "ui.table", "Row height", |ui| {
            let columns = [TableColumn::new("File"), TableColumn::new("Size").w(84)];
            ui.table(&columns, 50).row_height(24).h(130).show(|row, i| {
                row.text(format_args!("report-{i:02}.pdf")).text_sm();
                row.text(format_args!("{} KB", 120 + i * 7)).text_sm().mono();
            });
        });
        row(ui, "ui.table", "Cells with any widget", |ui| {
            let columns = [TableColumn::new("File"), TableColumn::new("State").w(100)];
            ui.table(&columns, 3).h(130).show(|row, i| {
                row.cell(|ui| {
                    ui.row().gap(8).children(|ui| {
                        ui.icon(IconName::File);
                        ui.text(format_args!("report-{i:02}.pdf"));
                    });
                });
                row.cell(|ui| {
                    ui.badge("Synced").success();
                });
            });
        });
        row(ui, "ui.pagination", "Pages, gaps, simple, disabled", |ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                ui.row().gap(12).children(|ui| {
                    ui.pagination(&mut self.pager, 10);
                    ui.text(format_args!("Page {}", self.pager + 1)).text_sm().muted();
                });
                ui.pagination(&mut self.pager_many, 42).siblings(2);
                ui.pagination(&mut self.pager_simple, 5).simple();
                ui.pagination(&mut self.pager_off, 5).simple().disabled(true);
            });
        });
        row(
            ui,
            "ui.breadcrumb",
            "Links back up the path, the page last",
            |ui| {
                ui.breadcrumb().children(|path| {
                    path.item("Home").icon(IconName::Home);
                    path.item("Projects");
                    path.item("CPUI");
                    path.current("Docs");
                });
            },
        );
        row(ui, "ui.steps", "Done, current and to come", |ui| {
            ui.steps(1).children(|steps| {
                steps.item("Account");
                steps.item("Profile").description("Name and photo");
                steps.item("Review");
            });
        });
        row(ui, "ui.tree", "Tree: expanding, arrow keys", |ui| {
            ui.tree(&mut self.folder).children(|tree| {
                tree.item(1, "src").icon(IconName::Folder).default_open(true).children(|tree| {
                    tree.item(2, "main.rs").icon(IconName::File).show();
                    tree.item(3, "ui").icon(IconName::Folder).children(|tree| {
                        tree.item(4, "button.rs").icon(IconName::File).show();
                    });
                });
                tree.item(5, "Cargo.toml").icon(IconName::File).show();
            });
        });
    }

    fn popups(&mut self, ui: &mut Ui<'_>) {
        group(ui, "Popups and menus");
        row(
            ui,
            "ui.popover",
            "Popover: click outside or press Esc to close",
            |ui| {
                let more = ui.button("Open popover").outline().response();
                ui.popover(&more).children(|ui| {
                    ui.text("Popover").font_bold();
                    ui.text("Click outside the panel or press Esc to close.").text_sm().muted();
                });
            },
        );
        row(ui, "ui.popover", "Alignment", |ui| {
            // Apart, so that where each panel sits under its button shows.
            ui.row().gap(56).children(|ui| {
                for (name, align) in [
                    ("Start", Align::Start),
                    ("Center", Align::Center),
                    ("End", Align::End),
                ] {
                    let button = ui.button(name).outline().response();
                    ui.popover(&button).align(align).w(200).children(|ui| {
                        ui.text(format_args!("Aligned to the {}", name.to_lowercase())).text_sm();
                    });
                }
            });
        });
        row(ui, "ui.popover", "Side", |ui| {
            ui.row().gap(8).children(|ui| {
                for (name, side) in [
                    ("Left", Side::Left),
                    ("Bottom", Side::Bottom),
                    ("Right", Side::Right),
                ] {
                    let button = ui.button(name).outline().response();
                    ui.popover(&button).side(side).children(|ui| {
                        ui.text(format_args!("On the {}", name.to_lowercase())).text_sm();
                    });
                }
            });
        });
        row(ui, "ui.popover", "With a form", |ui| {
            let size = ui.button("Dimensions").outline().response();
            ui.popover(&size).w(280).children(|ui| {
                // The heading and what it is about, close together.
                ui.column().gap(2).children(|ui| {
                    ui.text("Dimensions").font_medium();
                    ui.text("Set the size of the layer.").text_sm().muted();
                });
                // Labels beside their inputs, in one column.
                ui.form().children(|ui| {
                    ui.field("Width").children(|ui| {
                        ui.text_input(&mut self.width).w_fill();
                    });
                    ui.field("Height").children(|ui| {
                        ui.text_input(&mut self.height).w_fill();
                    });
                });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    let cancel = ui.button("Cancel").outline().clicked();
                    let apply = ui.button("Apply").primary().clicked();
                    if cancel || apply {
                        ui.close_popover();
                    }
                });
            });
        });
        row(ui, "ui.dialog", "Dialog", |ui| {
            if ui.button("Open dialog").outline().clicked() {
                ui.open_dialog("rename");
            }
            ui.dialog("rename").title("Rename").children(|ui| {
                ui.text_input(&mut self.name).autofocus();
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    let cancel = ui.button("Cancel").outline().clicked();
                    let save = ui.button("Save").primary().clicked();
                    if cancel || save {
                        ui.close_dialog("rename");
                    }
                });
            });
        });
        row(
            ui,
            "ui.sheet",
            "Sheet: a panel along an edge of the window",
            |ui| {
                if ui.button("Open sheet").outline().clicked() {
                    ui.open_dialog("profile");
                }
                let sheet = ui.sheet("profile").title("Edit profile");
                let sheet = sheet.description("Changes are saved when you press Save.");
                sheet.children(|ui| {
                    ui.field("Name").children(|ui| {
                        ui.text_input(&mut self.full_name).placeholder("Jane Doe");
                    });
                    ui.field("Username").children(|ui| {
                        ui.text_input(&mut self.username);
                    });
                    // The buttons go to the bottom of the sheet.
                    ui.spacer();
                    ui.row().w_fill().gap(8).justify_end().children(|ui| {
                        let cancel = ui.button("Cancel").outline().clicked();
                        let save = ui.button("Save").primary().clicked();
                        if cancel || save {
                            ui.close_dialog("profile");
                        }
                    });
                });
            },
        );
        row(ui, "ui.sheet", "Side", |ui| {
            ui.row().gap(8).children(|ui| {
                for (name, side) in [
                    ("Left", Side::Left),
                    ("Right", Side::Right),
                    ("Top", Side::Top),
                    ("Bottom", Side::Bottom),
                ] {
                    if ui.button(name).outline().clicked() {
                        ui.open_dialog(("sheet", name));
                    }
                    let sheet = ui.sheet(("sheet", name)).title(name).side(side).size(240);
                    sheet.children(|ui| {
                        ui.text("Press Esc or click outside to close.").muted();
                    });
                }
            });
        });
        row(
            ui,
            "ui.drawer",
            "Drawer: drag the handle down to close",
            |ui| {
                if ui.button("Open drawer").outline().clicked() {
                    ui.open_dialog("goal");
                }
                let drawer = ui.drawer("goal").title("Move goal");
                drawer.description("Set your daily activity goal.").children(|ui| {
                    ui.number_input(&mut self.goal, 0..=1000).step(10).w_fill();
                    if ui.button("Submit").primary().w_fill().clicked() {
                        ui.close_dialog("goal");
                    }
                    if ui.button("Cancel").outline().w_fill().clicked() {
                        ui.close_dialog("goal");
                    }
                });
            },
        );
        row(ui, "ui.alert_dialog", "Alert dialog", |ui| {
            if ui.button("Delete file…").danger().clicked() {
                ui.open_dialog("delete");
            }
            ui.alert_dialog("delete", "Delete this file?")
                .description("The file is removed from this device and from everyone it is shared with. This cannot be undone.")
                .cancel("Cancel")
                .confirm("Delete")
                .danger();
        });
        row(ui, "ui.alert_dialog", "Acting on the answer", |ui| {
            if ui.button("Reset settings…").outline().clicked() {
                ui.open_dialog("reset");
            }
            // True once, in the frame the confirm button is pressed.
            if ui.alert_dialog("reset", "Reset all settings?").confirm("Reset").confirmed() {
                ui.toast("Settings reset");
            }
        });
        row(ui, "ui.dropdown_menu", "Dropdown menu", |ui| {
            let more = ui.button("Options").outline().icon_end(IconName::ChevronDown);
            let more = more.response();
            ui.dropdown_menu(&more).children(|ui| {
                ui.menu_label("My account");
                ui.menu_item("Profile").icon(IconName::User);
                ui.menu_item("Settings")
                    .icon(IconName::Settings)
                    .shortcut(Shortcut::command(','));
                ui.menu_separator();
                ui.menu_item("Sign out").danger();
            });
        });
        row(ui, "ui.dropdown_menu", "Sections and descriptions", |ui| {
            let more = ui
                .button("More")
                .icon(IconName::More)
                .icon_only()
                .ghost()
                .tooltip("More actions")
                .response();
            ui.dropdown_menu(&more).children(|ui| {
                ui.menu_label("Actions");
                ui.menu_item("New file")
                    .icon(IconName::Plus)
                    .description("Create a new file")
                    .shortcut(Shortcut::command('n'));
                ui.menu_item("Edit file")
                    .icon(IconName::Edit)
                    .description("Make changes")
                    .shortcut(Shortcut::command('e'));
                ui.menu_separator();
                ui.menu_label("Danger zone");
                ui.menu_item("Delete file")
                    .icon(IconName::Trash)
                    .description("Move to trash")
                    .danger();
            });
        });
        row(
            ui,
            "ui.dropdown_menu",
            "Several switched on at once",
            |ui| {
                let view = ui.button("View").outline().icon_end(IconName::ChevronDown);
                let view = view.response();
                // A checked item leaves the menu open, so several can be changed in a row.
                ui.dropdown_menu(&view).children(|ui| {
                    ui.menu_label("Show");
                    for (shown, name) in
                        self.menu_shown.iter_mut().zip(["Toolbar", "Sidebar", "Status bar"])
                    {
                        if ui.menu_item(name).checked(*shown).clicked() {
                            *shown = !*shown;
                        }
                    }
                });
            },
        );
        row(ui, "ui.dropdown_menu", "Disabled items", |ui| {
            let edit = ui.button("Edit").outline().icon_end(IconName::ChevronDown);
            let edit = edit.response();
            ui.dropdown_menu(&edit).children(|ui| {
                ui.menu_item("Undo").shortcut(Shortcut::command('z'));
                ui.menu_item("Redo").shortcut(Shortcut::command('z').shift()).disabled(true);
                ui.menu_separator();
                ui.menu_item("Paste").shortcut(Shortcut::command('v')).disabled(true);
            });
        });
        row(ui, "ui.context_menu", "Context menu", |ui| {
            let area = ui.row().w_fill().h(160).center().bg_muted().rounded_md();
            let ((), area) = area.children_with_response(|ui| {
                ui.text("Right-click in this area").text_sm().muted();
            });
            // Any menu content: labels, icons, shortcuts, separators, disabled and danger items.
            ui.context_menu(&area).children(|ui| {
                ui.menu_label("Edit");
                ui.menu_item("Undo").icon(IconName::Undo).shortcut(Shortcut::command('z'));
                ui.menu_item("Redo")
                    .icon(IconName::Redo)
                    .shortcut(Shortcut::command('z').shift())
                    .disabled(true);
                ui.menu_separator();
                ui.menu_item("Cut").shortcut(Shortcut::command('x'));
                ui.menu_item("Copy").shortcut(Shortcut::command('c'));
                ui.menu_item("Paste").shortcut(Shortcut::command('v'));
                ui.menu_separator();
                ui.menu_item("Delete").icon(IconName::Trash).danger();
            });
        });
        row(ui, "ui.menu_bar · ui.menu", "Menu bar and menus", |ui| {
            ui.menu_bar().children(|ui| {
                ui.menu("File").children(|ui| {
                    ui.menu_item("New").shortcut(Shortcut::command('n'));
                    ui.menu_item("Open…").shortcut(Shortcut::command('o'));
                    ui.menu_separator();
                    ui.menu_item("Save").shortcut(Shortcut::command('s'));
                    ui.menu_item("Save As…").shortcut(Shortcut::command('s').shift());
                });
                ui.menu("Edit").children(|ui| {
                    ui.menu_item("Undo").shortcut(Shortcut::command('z'));
                    ui.menu_item("Redo").shortcut(Shortcut::command('z').shift());
                    ui.menu_separator();
                    ui.menu_item("Cut").shortcut(Shortcut::command('x'));
                    ui.menu_item("Copy").shortcut(Shortcut::command('c'));
                    ui.menu_item("Paste").shortcut(Shortcut::command('v'));
                });
                ui.menu("View").children(|ui| {
                    ui.menu_item("Zoom In").shortcut(Shortcut::command('+'));
                    ui.menu_item("Zoom Out").shortcut(Shortcut::command('-'));
                    ui.menu_separator();
                    ui.menu_item("Full Screen").shortcut(Shortcut::command('f').shift());
                });
                ui.menu("Help").children(|ui| {
                    ui.menu_item("Documentation");
                    ui.menu_item("Keyboard Shortcuts");
                });
            });
        });
        row(
            ui,
            "ui.menu_item",
            "Menu items, separator, group label",
            |ui| {
                ui.menu_bar().children(|ui| {
                    ui.menu("File").children(|ui| {
                        ui.menu_label("Document");
                        ui.menu_item("New").icon(IconName::File).shortcut(Shortcut::command('n'));
                        ui.menu_item("Open…")
                            .icon(IconName::Folder)
                            .shortcut(Shortcut::command('o'));
                        ui.menu_item("Download").icon(IconName::Download);
                        ui.menu_separator();
                        ui.menu_label("Share");
                        ui.menu_item("Copy Link")
                            .icon(IconName::Copy)
                            .shortcut(Shortcut::command('l'));
                        ui.menu_item("Send by Mail").icon(IconName::Mail);
                        ui.menu_separator();
                        ui.menu_item("Delete").icon(IconName::Trash).danger();
                    });
                    ui.menu("Edit").children(|ui| {
                        ui.menu_label("Clipboard");
                        ui.menu_item("Cut").shortcut(Shortcut::command('x'));
                        ui.menu_item("Copy").icon(IconName::Copy).shortcut(Shortcut::command('c'));
                        ui.menu_item("Paste").shortcut(Shortcut::command('v'));
                    });
                });
            },
        );
        row(ui, "ui.menu_item", "Disabled", |ui| {
            ui.menu_bar().children(|ui| {
                ui.menu("Edit").children(|ui| {
                    // Nothing to redo, and nothing selected to cut or copy.
                    ui.menu_item("Undo").shortcut(Shortcut::command('z'));
                    ui.menu_item("Redo").shortcut(Shortcut::command('z').shift()).disabled(true);
                    ui.menu_separator();
                    ui.menu_item("Cut").shortcut(Shortcut::command('x')).disabled(true);
                    ui.menu_item("Copy").shortcut(Shortcut::command('c')).disabled(true);
                    ui.menu_item("Paste").shortcut(Shortcut::command('v'));
                });
                ui.menu("View").children(|ui| {
                    ui.menu_item("Zoom In").shortcut(Shortcut::command('+'));
                    ui.menu_item("Zoom Out").shortcut(Shortcut::command('-')).disabled(true);
                });
            });
        });
        row(ui, "ui.toast", "Toast, dismisses itself", |ui| {
            if ui.button("Show toast").outline().clicked() {
                ui.toast("Saved").success();
            }
        });
        row(ui, "ui.toast", "Tone and description", |ui| {
            if ui.button("Show error").outline().clicked() {
                ui.toast("Upload failed")
                    .description("Check your connection and try again.")
                    .danger();
            }
        });
        row(ui, "ui.toast", "Several at once", |ui| {
            // Each has a key of its own, so a new one joins the stack. Point at the stack to open it.
            if ui.button("Add toast").outline().clicked() {
                self.toasts += 1;
                let toast = ui.toast(format_args!("Message {}", self.toasts));
                toast.description("Point at the stack to open it.").key(self.toasts);
            }
        });
        row(ui, "ui.toast", "With an action", |ui| {
            if ui.button("Delete note").outline().clicked() {
                ui.toast("Note deleted").action("Undo", Command::Undo);
            }
            // True once, in the frame the toast's button is pressed.
            if ui.action(Command::Undo) {
                ui.toast("Note restored").success();
            }
        });
        row(ui, "ui.toast", "Position", |ui| {
            ui.grid_cols(3).gap(8).children(|ui| {
                for (name, position) in [
                    ("Top left", ToastPosition::TopLeft),
                    ("Top center", ToastPosition::TopCenter),
                    ("Top right", ToastPosition::TopRight),
                    ("Bottom left", ToastPosition::BottomLeft),
                    ("Bottom center", ToastPosition::BottomCenter),
                    ("Bottom right", ToastPosition::BottomRight),
                ] {
                    if ui.button(name).outline().w_fill().clicked() {
                        // For this toast and the ones after it.
                        ui.set_toast_position(position);
                        ui.toast(name);
                    }
                }
            });
        });
        row(ui, "ui.toast", "Stays until closed", |ui| {
            ui.row().gap(8).children(|ui| {
                if ui.button("Start").outline().clicked() {
                    // The key names the toast, to update or close it later.
                    ui.toast("Exporting…").key("export").persistent();
                }
                if ui.button("Finish").outline().clicked() {
                    ui.close_toast("export");
                }
            });
        });
        row(
            ui,
            "tooltip (any widget)",
            "Appears after hovering for a moment",
            |ui| {
                ui.button("Hover me").outline().tooltip("This is a tooltip");
            },
        );
        row(
            ui,
            "ui.tooltip_with",
            "Placed on a side, after a delay",
            |ui| {
                let hover = ui.button("Hover me").outline().response();
                ui.tooltip_with(&hover, "On top, centered, after 600 ms")
                    .side(Side::Top)
                    .align(Align::Center)
                    .delay(std::time::Duration::from_millis(600));
            },
        );
        row(ui, "ui.tooltip_with", "With content of its own", |ui| {
            let hover = ui.button("Hover me").outline().response();
            ui.tooltip_with(&hover, "Save: writes the file to disk").children(|ui| {
                ui.text("Save").font_medium();
                ui.text("Writes the file to disk");
            });
        });
        row(
            ui,
            "ui.hover_card",
            "Opens while the pointer rests on the trigger",
            |ui| {
                let name = ui.button("@cpui").link().response();
                ui.hover_card(&name).w(260).children(|ui| {
                    ui.text("CPUI").font_semibold();
                    ui.text("Native interfaces drawn on the CPU.").text_sm().muted();
                });
            },
        );
    }

    fn layout(&mut self, ui: &mut Ui<'_>) {
        group(ui, "Layout");
        row(ui, "ui.row", "Horizontal", |ui| {
            ui.row().gap(8).children(|ui| {
                ui.button("Cancel");
                ui.button("Save").primary();
            });
        });
        row(ui, "ui.row", "Cross-axis alignment", |ui| {
            // Rows center their children; `items_start` and `items_end` move them.
            ui.row().gap(8).items_end().children(|ui| {
                ui.button("Large").large();
                ui.button("Default");
                ui.button("Small").small();
            });
        });
        row(ui, "ui.row", "Space between", |ui| {
            ui.row().w_fill().justify_between().children(|ui| {
                ui.text("3 files selected").muted();
                ui.button("Clear").small();
            });
        });
        row(ui, "ui.row", "Centered and at the end", |ui| {
            ui.column().w_fill().p(8).gap(8).bordered().rounded_md().children(|ui| {
                ui.row().w_fill().justify_center().children(|ui| {
                    ui.button("Centered").outline();
                });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    ui.button("Cancel");
                    ui.button("Save").primary();
                });
            });
        });
        row(ui, "ui.column", "Vertical", |ui| {
            ui.column().gap(4).children(|ui| {
                ui.text("Documents").font_bold();
                ui.text("128 items").text_sm().muted();
            });
        });
        row(ui, "ui.column", "Centered children", |ui| {
            ui.column().w_fill().gap(4).items_center().children(|ui| {
                ui.icon(IconName::Folder).size(24);
                ui.text("Documents").font_bold();
                ui.text("128 items").text_sm().muted();
            });
        });
        row(ui, "ui.flow", "Wraps when a line is full", |ui| {
            ui.flow().gap(6).children(|ui| {
                for i in 1..=14 {
                    ui.badge(format_args!("Tag {i}"));
                }
            });
        });
        row(ui, "ui.flow", "Separate gaps", |ui| {
            ui.flow().gap_x(6).gap_y(12).children(|ui| {
                for i in 1..=14 {
                    ui.badge(format_args!("Tag {i}"));
                }
            });
        });
        row(ui, "ui.grid", "Columns from a minimum column width", |ui| {
            ui.grid(100).gap(8).children(|ui| {
                for name in [
                    "Network", "Display", "Sound", "Battery", "Keyboard", "Mouse",
                ] {
                    ui.button(name).outline().w_fill();
                }
            });
        });
        row(
            ui,
            "ui.stack",
            "Stack: each child aligns on its own",
            |ui| {
                let t = ui.theme();
                ui.stack().children(|ui| {
                    ui.row().size(40, 40).center().bg_muted().rounded_full().children(|ui| {
                        ui.icon(IconName::User).size(18);
                    });
                    // The status dot sits in the bottom right corner.
                    ui.row()
                        .size(12, 12)
                        .bg(t.foreground)
                        .border(2, t.background)
                        .rounded_full()
                        .self_end()
                        .justify_self_end();
                });
            },
        );
        row(
            ui,
            "absolute (any widget)",
            "Absolute: out of the flow, placed by its distances from the edges",
            |ui| {
                let t = ui.theme();
                ui.row().size(40, 40).center().bg_muted().rounded_full().children(|ui| {
                    ui.icon(IconName::User).size(18);
                    ui.row()
                        .size(12, 12)
                        .bg(t.foreground)
                        .border(2, t.background)
                        .rounded_full()
                        .absolute()
                        .right(-2)
                        .bottom(-2);
                });
            },
        );
        row(
            ui,
            "ui.row",
            "Text of different sizes on one baseline",
            |ui| {
                ui.row().gap(6).items_baseline().children(|ui| {
                    ui.title("1,284");
                    ui.text("files").muted();
                });
            },
        );
        row(ui, "ui.row", "Self alignment, even spacing", |ui| {
            ui.column().w_fill().p(12).gap(12).bordered().rounded_md().children(|ui| {
                ui.row().w_fill().justify_evenly().muted().children(|ui| {
                    ui.text("Overview");
                    ui.text("Files");
                    ui.text("Settings");
                });
                ui.separator();
                ui.button("Done").outline().small().self_end();
            });
        });
        row(
            ui,
            "ui.grid_cols · .col_span",
            "Fixed-column grid and column spans",
            |ui| {
                ui.grid_cols(4).gap(8).children(|ui| {
                    ui.button("Span 2").outline().w_fill().col_span(2);
                    ui.button("One").outline().w_fill();
                    ui.button("One").outline().w_fill();
                    ui.button("One").outline().w_fill();
                    ui.button("Span 3").outline().w_fill().col_span(3);
                });
            },
        );
        row(ui, "ui.row", "Who gives way when space runs out", |ui| {
            ui.row().w(260).px(12).py(8).gap(8).bordered().rounded_md().children(|ui| {
                ui.icon(IconName::File);
                // The file name stays whole; the path truncates first.
                ui.text("notes-2026.md").truncate().layout_priority(1.0);
                ui.text("~/Documents/work/archive/2026").text_sm().truncate().muted();
            });
        });
        row(
            ui,
            "ui.available_width",
            "Layout chosen by the container's width",
            |ui| {
                // Side by side when there is room, otherwise one above the other.
                let wide = ui.available_width() >= 300.0;
                let panel = if wide { ui.row() } else { ui.column() };
                panel.w_fill().gap(8).children(|ui| {
                    ui.text_input(&mut self.query).icon(IconName::Search);
                    ui.button("Search").primary();
                });
            },
        );
        row(ui, "ui.container", "A box with any style", |ui| {
            let t = ui.theme();
            let style = Style::column()
                .w_fill()
                .p(14)
                .gap(2)
                .rounded(12)
                .border(1, t.accent)
                .bg(t.surface)
                .shadow(12, 2, t.shadow);
            ui.container(style).children(|ui| {
                ui.text("Custom styled container").font_bold();
                ui.text("p(14) · rounded(12) · border · shadow").text_sm().muted();
            });
        });
        row(
            ui,
            "ui.container",
            "Gradients, some corners and dashed borders",
            |ui| {
                let t = ui.theme();
                let padded = Style::row().p(12);
                ui.row().gap(16).children(|ui| {
                    let fade = Gradient::linear(90.0, t.accent, t.accent.alpha(0.0));
                    ui.container(padded).rounded_md().bg_gradient(fade).children(|ui| {
                        ui.text("Gradient").text_color(t.accent_foreground);
                    });
                    ui.container(padded).bg_muted().rounded_t_lg().children(|ui| {
                        ui.text("Top corners");
                    });
                    ui.container(padded)
                        .rounded_md()
                        .border(1, t.border_strong)
                        .border_dashed()
                        .children(|ui| {
                            ui.text("Dashed");
                        });
                });
            },
        );
        row(ui, "ui.container", "Theme shorthands", |ui| {
            let padded = Style::row().p(12);
            ui.row().p(16).gap(16).children(|ui| {
                ui.container(padded).bordered().rounded_md().children(|ui| {
                    ui.text("Bordered");
                });
                ui.container(padded).bg_muted().rounded_md().children(|ui| {
                    ui.text("Muted");
                });
                ui.container(padded).bg_surface().rounded_md().shadow_md().children(|ui| {
                    ui.text("Shadow");
                });
            });
        });
        row(
            ui,
            "ui.container",
            "Aspect ratio: height follows width",
            |ui| {
                // The same width at three ratios: only the height differs.
                let muted = ui.theme().muted;
                ui.row().gap(16).items_end().children(|ui| {
                    for (label, ratio) in
                        [("16 : 9", 16.0 / 9.0), ("4 : 3", 4.0 / 3.0), ("1 : 1", 1.0)]
                    {
                        ui.column().gap(6).items_center().children(|ui| {
                            ui.row()
                                .w(112)
                                .aspect_ratio(ratio)
                                .rounded_md()
                                .bg(muted)
                                .children(|_| {});
                            ui.text(label).text_sm().muted();
                        });
                    }
                });
            },
        );
        row(ui, "ui.card", "Card", |ui| {
            ui.card().children(|ui| {
                ui.heading("Card");
                ui.text("A group with a border and padding.").text_sm().muted();
            });
        });
        row(ui, "ui.resizable", "Split panes: drag the divider", |ui| {
            ui.column().h(96).bordered().rounded_md().children(|ui| {
                ui.resizable(&mut self.sidebar)
                    .min(80)
                    .max(280)
                    .first(|ui| {
                        ui.column().p(10).children(|ui| {
                            ui.text("Folders");
                        });
                    })
                    .second(|ui| {
                        ui.column().p(10).children(|ui| {
                            ui.text("The second pane takes the remaining width.");
                        });
                    });
            });
        });
        row(ui, "ui.resizable", "Vertical", |ui| {
            ui.column().w_fill().h(120).bordered().rounded_md().children(|ui| {
                ui.resizable(&mut self.split)
                    .vertical()
                    .min(32)
                    .first(|ui| {
                        ui.column().p(10).children(|ui| {
                            ui.text("Editor");
                        });
                    })
                    .second(|ui| {
                        ui.column().p(10).children(|ui| {
                            ui.text("Output");
                        });
                    });
            });
        });
        row(ui, "ui.scroll", "Scroll area (horizontal here)", |ui| {
            ui.scroll().flex_row().w_fill().gap(8).py(4).children(|ui| {
                for i in 0..20 {
                    ui.button(format_args!("Item {i}")).small();
                }
            });
        });
        row(ui, "ui.scroll", "Vertical", |ui| {
            ui.scroll().w_fill().h(96).p(8).gap(4).bordered().rounded_md().children(|ui| {
                for i in 1..=20 {
                    ui.text(format_args!("Line {i}")).text_sm();
                }
            });
        });
        row(ui, "ui.overlay", "A layer above other content", |ui| {
            let toggle = ui.button("Show overlay").outline().response();
            if toggle.clicked() {
                self.overlay = !self.overlay;
            }
            // Fades in and out: the layer is declared for as long as any of it shows.
            let shown = ui.animate("overlay", if self.overlay { 1.0 } else { 0.0 });
            if shown > 0.0 {
                ui.overlay(Place::Below(toggle.rect()))
                    .p(10)
                    .bg_surface()
                    .bordered()
                    .rounded_md()
                    .opacity(shown)
                    .offset(0, (shown - 1.0) * 4.0)
                    .children(|ui| {
                        ui.text("Overlay: takes no space, is not clipped").text_sm();
                    });
            }
        });
        row(
            ui,
            "ui.floating_panel",
            "Moved by its title bar, resized by its edges",
            |ui| {
                if ui.button("Show panel").outline().clicked() {
                    self.panel.get_or_insert(((48.0, 96.0), (280.0, 160.0)));
                }
                if let Some((at, size)) = &mut self.panel {
                    let panel = ui.floating_panel(at).title("Layers").closable().resizable(size);
                    let ((), response) = panel.children_with_response(|ui| {
                        for layer in ["Background", "Outline", "Guides"] {
                            ui.text(layer).text_sm();
                        }
                    });
                    if response.closed() {
                        self.panel = None;
                    }
                }
            },
        );
        row(ui, "ui.separator", "Separator", |ui| {
            ui.column().w_fill().gap(6).children(|ui| {
                ui.text("Above").text_sm();
                ui.separator();
                ui.text("Below").text_sm();
            });
        });
        row(
            ui,
            "ui.vertical_separator",
            "Between groups of buttons",
            |ui| {
                ui.row().h(32).gap(8).children(|ui| {
                    ui.button("Undo");
                    ui.button("Redo");
                    ui.vertical_separator();
                    ui.button("Find");
                });
            },
        );
        row(ui, "ui.spacer", "Fills the remaining space", |ui| {
            ui.row().w_fill().children(|ui| {
                ui.text("3 files selected").muted();
                ui.spacer();
                ui.button("Clear").small();
            });
        });
    }

    fn custom(&mut self, ui: &mut Ui<'_>) {
        group(ui, "Custom drawing");
        row(ui, "ui.canvas", "Canvas: draw with Painter", |ui| {
            ui.canvas(400, 56).paint(|p| {
                let (w, h) = p.size();
                let accent = p.theme().accent;
                let values = [0.42, 0.7, 0.55, 0.9, 0.35, 0.62, 0.8, 0.48];
                // Bars with gaps between them, touching both edges of the canvas.
                let gap = 8.0;
                let bar = (w + gap) / values.len() as f32 - gap;
                for (i, v) in values.iter().enumerate() {
                    let rect = Rect::new(i as f32 * (bar + gap), h - v * h, bar, v * h);
                    p.rounded(rect, 4.0, accent);
                }
            });
        });
        row(ui, "ui.canvas", "Lines, circles, icons and text", |ui| {
            ui.canvas(400, 56).paint(|p| {
                let t = *p.theme();
                p.line((4.0, 28.0), (120.0, 28.0), 2.0, t.border_strong);
                p.circle((164.0, 28.0), 20.0, 2.0, t.accent);
                p.icon(
                    IconName::Star,
                    Rect::new(212.0, 16.0, 24.0, 24.0),
                    t.foreground,
                );
                p.text(
                    Font::ui(14.0),
                    (260.0, 19.0),
                    "Drawn text",
                    t.muted_foreground,
                );
            });
        });
        row(
            ui,
            "ui.custom_area",
            "Custom widget: drawn in App::paint",
            |ui| {
                // `App::paint` gets the tag back and draws into the area.
                ui.custom_area(CUSTOM_TAG, 400, 24);
            },
        );
        row(ui, "ui.custom_area", "Animated: a waveform", |ui| {
            // `App::paint` draws 200 bars straight into the frame; none of them is a widget.
            self.ink = ui.theme().accent;
            ui.custom_area(WAVE_TAG, 400, 56);
            let now = ui.elapsed().as_secs_f32();
            if self.wave_playing {
                // The wave moves with the clock, and asks for the next frame only while playing.
                self.wave_time += now - self.wave_seen;
                ui.request_repaint();
            }
            self.wave_seen = now;
            let label = if self.wave_playing { "Pause" } else { "Play" };
            if ui.button(label).small().clicked() {
                self.wave_playing = !self.wave_playing;
            }
        });
        row(
            ui,
            "ui.custom_area",
            "Drawn again only when the data changes",
            |ui| {
                // With a revision, the area is repainted only when the number changes.
                ui.custom_area(CELLS_TAG, 400, 64).revision(self.cells_version);
                if ui.button("Shuffle").small().clicked() {
                    self.cells_version += 1;
                }
            },
        );
    }
}
