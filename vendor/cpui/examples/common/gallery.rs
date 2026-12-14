//! Gallery shared by the `gallery` example, the documentation site and snapshot tests.

use cpui::{
    Align, App, Color, Date, IconName, Locale, Rect, Shortcut, Sizing, Sort, SortDirection, Style,
    TableColumn, Ui,
};

cpui::actions! {
    enum Command {
        Undo = "undo",
    }
}

/// The blocks, in the order they are placed.
const BLOCKS: usize = 16;
/// Narrowest column, and the space between columns and between blocks.
const COLUMN_MIN: f32 = 280.0;
const GAP_X: f32 = 40.0;
const GAP_Y: f32 = 48.0;

#[derive(Default)]
pub struct Gallery {
    /// Shown on a web page, which scrolls: no menu bar, only room for focus rings around, and no
    /// dialog or toasts, which would cover only the gallery's part of the page.
    pub in_page: bool,
    /// Height of everything below the menu bar in the last frame.
    pub height: f32,
    pub name: String,
    pub note: String,
    pub template: usize,
    pub git: bool,
    pub tried: bool,
    /// The name of the project last created.
    pub created: Option<String>,
    pub day: Option<Date>,
    pub notify: bool,
    pub motion: bool,
    pub volume: f64,
    pub density: usize,
    pub query: String,
    pub row: Option<usize>,
    pub sort: Option<Sort>,
    pub folder: Option<u32>,
    pub due: Option<Date>,
    pub color: Swatch,
    pub zone: usize,
    pub file_tab: usize,
    pub threads: f64,
    pub redraw: u8,
    pub deleted: u32,
    pub upload: u32,
    pub dialog_open: bool,
    pub fullscreen: bool,
    /// Seconds the wave has played, the clock when it last ran, and whether it is playing.
    pub wave_time: f32,
    pub wave_seen: f32,
    pub wave_playing: bool,
    /// Changes the pattern of the cells.
    pub cells: u64,
    /// Where the name input, the template select and the popover button were last drawn.
    pub input: Rect,
    pub select: Rect,
    pub more: Rect,
    pub masonry: Masonry,
}

/// The color picker's color, blue to begin with.
pub struct Swatch(pub Color);

impl Default for Swatch {
    fn default() -> Swatch {
        Swatch(Color::hex(0x2563eb))
    }
}

/// Which column each block is in. Placed once from the blocks' heights, then kept, so that a
/// block that grows does not move to another column.
#[derive(Default)]
pub struct Masonry {
    columns: Vec<Vec<usize>>,
    heights: [f32; BLOCKS],
    placed: bool,
}

impl Masonry {
    /// Starts over with `count` columns, the blocks dealt in turn until their heights are known.
    fn reset(&mut self, count: usize) {
        self.columns = vec![Vec::new(); count];
        for block in 0..BLOCKS {
            self.columns[block % count].push(block);
        }
        self.placed = false;
    }

    /// Puts each block in the shortest column so far. Returns `false` until every height is known.
    fn place(&mut self) -> bool {
        if self.heights.contains(&0.0) {
            return false;
        }
        let count = self.columns.len();
        let mut columns = vec![Vec::new(); count];
        let mut tops = vec![0.0; count];
        for (block, height) in self.heights.iter().enumerate() {
            let shortest = (0..count).fold(0, |a, b| if tops[b] < tops[a] { b } else { a });
            columns[shortest].push(block);
            tops[shortest] += height + GAP_Y;
        }
        self.columns = columns;
        self.placed = true;
        true
    }
}

impl Gallery {
    /// Whether the blocks have found their columns; until then they may still move.
    #[allow(dead_code)] // read by the site
    pub fn settled(&self) -> bool {
        self.masonry.placed
    }

    pub fn new() -> Gallery {
        Gallery {
            git: true,
            notify: true,
            volume: 64.0,
            density: 1,
            threads: 4.0,
            upload: 40,
            ..Gallery::default()
        }
    }
}

const TEMPLATES: [(usize, &str); 3] = [(0, "Empty window"), (1, "Counter"), (2, "Form")];
const ZONES: [(usize, &str); 5] = [
    (0, "UTC"),
    (1, "Central European Time"),
    (2, "China Standard Time"),
    (3, "Japan Standard Time"),
    (4, "Pacific Time"),
];

/// The files in the table, by stem and extension.
const KINDS: [(&str, &str); 6] = [
    ("notes", "md"),
    ("photo", "png"),
    ("draft", "txt"),
    ("scan", "pdf"),
    ("backup", "zip"),
    ("sketch", "svg"),
];
const FILES: usize = 120;

fn file_name(i: usize) -> String {
    let (stem, ext) = KINDS[i % KINDS.len()];
    format!("{stem}-{:03}.{ext}", i + 1)
}

/// Sizes in KB, varying with the index but the same every frame.
fn file_size(i: usize) -> usize {
    (i * 7919 + 1301) % 9000 + 40
}

fn size_text(kb: usize) -> String {
    if kb < 1000 {
        format!("{kb} KB")
    } else {
        format!("{:.1} MB", kb as f64 / 1000.0)
    }
}

/// A block of the page: a hairline, a title with the API that draws it, then `body`.
fn block(ui: &mut Ui<'_>, title: &str, api: &str, body: impl FnOnce(&mut Ui<'_>)) {
    let t = ui.theme();
    ui.column().w_fill().gap(16).children(|ui| {
        ui.container(Style::default().w_fill().h(1).bg(t.border));
        ui.row().w_fill().justify_between().items_center().children(|ui| {
            ui.text(title).font_medium();
            ui.text(api).text_sm().mono().muted();
        });
        body(ui);
    });
}

/// A label on the left and `control` on the right.
fn labelled(ui: &mut Ui<'_>, label: &str, control: impl FnOnce(&mut Ui<'_>)) {
    ui.row().w_fill().gap(12).items_center().justify_between().children(|ui| {
        ui.text(label).text_sm().muted();
        control(ui);
    });
}

impl App for Gallery {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if !self.in_page {
            self.menus(ui);
        }
        // A page keeps a little room for the focus rings at the edges.
        let pad = if self.in_page { 6.0 } else { 40.0 };
        let (width, _) = ui.window_size();
        let room = width - 2.0 * pad;
        let count = (((room + GAP_X) / (COLUMN_MIN + GAP_X)) as usize).clamp(1, 4);
        if self.masonry.columns.len() != count {
            self.masonry.reset(count);
        }
        ui.scroll().fill().children(|ui| {
            let page = ui.column().w_fill().px(pad).py(if self.in_page { pad } else { 36.0 });
            let (_, page) = page.children_with_response(|ui| {
                ui.row().w_fill().gap(GAP_X).items_start().children(|ui| {
                    for column in self.masonry.columns.clone() {
                        ui.column().w_fill().gap(GAP_Y).children(|ui| {
                            for block in column {
                                let (_, shown) =
                                    ui.column().w_fill().children_with_response(|ui| {
                                        ui.key(block, |ui| self.block(ui, block))
                                    });
                                self.masonry.heights[block] = shown.rect().h;
                            }
                        });
                    }
                });
            });
            self.height = page.rect().h;
        });
        if !self.masonry.placed && !self.masonry.place() {
            ui.request_repaint();
        }
    }
}

impl Gallery {
    fn block(&mut self, ui: &mut Ui<'_>, block: usize) {
        match block {
            0 => self.wave(ui),
            1 => self.project(ui),
            2 => self.calendar(ui),
            3 => self.preferences(ui),
            4 => self.files(ui),
            5 => self.text(ui),
            6 => self.cells(ui),
            7 => self.explorer(ui),
            8 => self.questions(ui),
            9 => self.buttons(ui),
            10 => self.pickers(ui),
            11 => self.overlays(ui),
            12 => self.shortcuts(ui),
            13 => self.code(ui),
            14 => self.rendering(ui),
            _ => self.feedback(ui),
        }
    }

    fn menus(&mut self, ui: &mut Ui<'_>) {
        ui.menu_bar().children(|ui| {
            ui.menu("File").children(|ui| {
                ui.menu_item("New").icon(IconName::Plus);
                ui.menu_item("Open…");
                ui.menu_separator();
                if ui.menu_item("Quit").clicked() {
                    ui.quit();
                }
            });
            ui.menu("Edit").children(|ui| {
                ui.menu_item("Undo").action(Command::Undo);
            });
            ui.menu("View").children(|ui| {
                let full = if self.fullscreen {
                    "Exit full screen"
                } else {
                    "Full screen"
                };
                if ui.menu_item(full).clicked() {
                    self.fullscreen = !self.fullscreen;
                    ui.set_fullscreen(self.fullscreen);
                }
                ui.menu_separator();
                ui.menu_label("Framework text");
                if ui.menu_item("中文").clicked() {
                    ui.set_locale(Locale::zh_cn());
                }
                if ui.menu_item("English").clicked() {
                    ui.set_locale(Locale::en());
                }
            });
        });
    }

    fn wave(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Waveform", "ui.canvas", |ui| {
            let time = self.wave_time;
            ui.canvas(Sizing::FILL, 96).paint(|p| {
                let (w, h) = p.size();
                let ink = p.theme().foreground;
                // Bars two pixels apart, as tall as two sines multiplied, one moving with time.
                let bars = (w / 2.0) as usize;
                for i in 0..bars {
                    let x = i as f32 / bars as f32;
                    let moving = (x * 9.0 - time * 2.0).sin() * (x * 53.0).sin();
                    let level = moving * (1.0 - (2.0 * x - 1.0).abs());
                    let bh = (level.abs() * h).max(1.0);
                    p.rect(Rect::new(i as f32 * 2.0, (h - bh) / 2.0, 1.0, bh), ink);
                }
            });
            let now = ui.elapsed().as_secs_f32();
            if self.wave_playing {
                // Asks for the next frame only while playing.
                self.wave_time += now - self.wave_seen;
                ui.request_repaint();
            }
            self.wave_seen = now;
            ui.row().gap(12).items_center().children(|ui| {
                let (label, icon) = if self.wave_playing {
                    ("Pause", IconName::Pause)
                } else {
                    ("Play", IconName::Play)
                };
                if ui.button(label).icon(icon).outline().small().clicked() {
                    self.wave_playing = !self.wave_playing;
                }
                ui.text("Drawn straight into the frame.").text_sm().muted();
            });
        });
    }

    fn project(&mut self, ui: &mut Ui<'_>) {
        block(ui, "New project", "ui.field", |ui| {
            self.input = ui
                .field("Name")
                .required()
                .children(|ui| ui.text_input(&mut self.name).placeholder("my-app").response())
                .rect();
            ui.field("Template").children(|ui| {
                let select = ui.select(&mut self.template, &TEMPLATES).aria_label("Template");
                self.select = select.response().rect();
            });
            ui.field("Description").children(|ui| {
                ui.textarea(&mut self.note).placeholder("Optional");
            });
            ui.checkbox(&mut self.git, "Create a Git repository");
            ui.row().w_fill().gap(8).children(|ui| {
                if ui.button("Cancel").outline().w_fill().clicked() {
                    self.name.clear();
                    self.note.clear();
                    self.tried = false;
                    self.created = None;
                }
                if ui.button("Create").primary().w_fill().clicked() {
                    self.tried = true;
                    let name = self.name.trim();
                    self.created = (!name.is_empty()).then(|| name.to_owned());
                }
            });
            // Always one line high, so that the block keeps its height.
            let t = ui.theme();
            ui.row().h(20).gap(6).items_center().children(|ui| {
                if self.tried && self.created.is_none() {
                    ui.text("Enter a name first.").text_sm().text_color(t.danger);
                } else if let Some(name) = &self.created {
                    ui.icon(IconName::Check).size(14).text_color(t.muted_foreground);
                    ui.text(format_args!("Created {name}")).text_sm().muted();
                }
            });
        });
    }

    fn calendar(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Calendar", "ui.calendar", |ui| {
            ui.calendar(&mut self.day);
        });
    }

    fn preferences(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Preferences", "ui.switch", |ui| {
            ui.switch(&mut self.notify, "Notify when a build finishes");
            ui.switch(&mut self.motion, "Reduce motion");
            ui.column().w_fill().gap(10).children(|ui| {
                labelled(ui, "Volume", |ui| {
                    ui.text(format_args!("{:.0}", self.volume)).text_sm().muted();
                });
                ui.slider(&mut self.volume, 0.0..=100.0).step(1.0).aria_label("Volume");
            });
            ui.segmented(&mut self.density).small().aria_label("Density").children(|group| {
                group.item(0, "Compact");
                group.item(1, "Default");
                group.item(2, "Roomy");
            });
        });
    }

    fn files(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Files", "ui.table", |ui| {
            ui.text_input(&mut self.query).placeholder("Filter").icon(IconName::Search);
            let query = self.query.trim().to_lowercase();
            let mut shown: Vec<usize> = (0..FILES)
                .filter(|&i| query.is_empty() || file_name(i).contains(&query))
                .collect();
            if let Some(sort) = self.sort {
                match sort.column {
                    1 => shown.sort_by_key(|&i| file_size(i)),
                    _ => shown.sort_by_key(|&i| file_name(i)),
                }
                if sort.direction == SortDirection::Descending {
                    shown.reverse();
                }
            }
            let columns = [
                TableColumn::new("Name").sortable(),
                TableColumn::new("Size").w(88).align(Align::End).sortable(),
            ];
            let table = ui.table(&columns, shown.len()).h(204).selected(&mut self.row);
            let table = table.sort(&mut self.sort).show(|row, i| {
                let file = shown[i];
                row.text(file_name(file));
                row.text(size_text(file_size(file))).muted();
            });
            if table.sort_changed() {
                self.row = None;
            }
        });
    }

    fn text(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Any script", "ui.text", |ui| {
            for (script, line) in [
                ("中文", "只重绘改变的部分。"),
                ("日本語", "変わった部分だけを描き直す。"),
                ("العربية", "يُكتب من اليمين إلى اليسار."),
                ("עברית", "נכתב מימין לשמאל."),
            ] {
                ui.row().w_fill().gap(16).children(|ui| {
                    ui.text(script).text_sm().muted().w(52);
                    ui.text(line).text_sm().w_fill().selectable();
                });
            }
        });
    }

    fn cells(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Cells", "ui.canvas", |ui| {
            let version = self.cells;
            ui.canvas(Sizing::FILL, 96).paint(|p| {
                let (w, h) = p.size();
                let ink = p.theme().foreground;
                let (size, gap) = (12.0, 2.0);
                let columns = ((w + gap) / (size + gap)) as u64;
                let rows = ((h + gap) / (size + gap)) as u64;
                for row in 0..rows {
                    for column in 0..columns {
                        // Each cell as strong as a number made from its place and the version.
                        let seed = (row * columns + column + 1) * (version * 2 + 1);
                        let mixed = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                        let mixed = (mixed ^ (mixed >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                        let level = (mixed >> 61) as f32 / 7.0;
                        let (x, y) = (column as f32 * (size + gap), row as f32 * (size + gap));
                        let cell = Rect::new(x, y, size, size);
                        p.rounded(cell, 2.0, ink.alpha(0.05 + 0.7 * level));
                    }
                }
            });
            if ui.button("Shuffle").icon(IconName::Refresh).outline().small().clicked() {
                self.cells += 1;
            }
        });
    }

    fn explorer(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Explorer", "ui.tree", |ui| {
            // A fixed height, which opening a folder does not change: it scrolls instead.
            ui.scroll().w_fill().h(196).children(|ui| {
                ui.tree(&mut self.folder).children(|tree| {
                    let src = tree.item(1, "src").icon(IconName::Folder).default_open(true);
                    src.children(|tree| {
                        tree.item(2, "main.rs").icon(IconName::File).show();
                        tree.item(3, "ui").icon(IconName::Folder).children(|tree| {
                            tree.item(4, "button.rs").icon(IconName::File).show();
                            tree.item(5, "table.rs").icon(IconName::File).show();
                        });
                    });
                    tree.item(6, "docs").icon(IconName::Folder).children(|tree| {
                        tree.item(7, "guide.md").icon(IconName::File).show();
                    });
                    tree.item(8, "Cargo.toml").icon(IconName::File).show();
                });
            });
        });
    }

    fn questions(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Questions", "ui.accordion", |ui| {
            // As tall as with any one answer open, so that opening another changes nothing.
            let tall = 176.0 * ui.theme().text_scale;
            ui.column().w_fill().h(tall).children(|ui| {
                ui.accordion().default_open(0).children(|a| {
                    for (question, answer) in [
                        (
                            "Does it need a GPU?",
                            "No. Every pixel is drawn on the CPU, so it runs where there is none.",
                        ),
                        (
                            "What is redrawn?",
                            "Only what changed. A window that is not changing costs nothing.",
                        ),
                        (
                            "Where does it run?",
                            "macOS is fully verified; the roadmap says where the others stand.",
                        ),
                    ] {
                        a.item(question).children(|ui| {
                            ui.text(answer).text_sm().muted();
                        });
                    }
                });
            });
        });
    }

    fn buttons(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Buttons", "ui.button", |ui| {
            ui.flow().gap(8).children(|ui| {
                ui.button("Primary").primary();
                ui.button("Secondary");
                ui.button("Outline").outline();
            });
            ui.flow().gap(8).children(|ui| {
                ui.button("New").icon(IconName::Plus).small();
                ui.button("Ghost").icon_end(IconName::ChevronRight).ghost().small();
                ui.button("Disabled").small().disabled(true);
                let refresh = ui.button("Refresh").icon(IconName::Refresh).outline().small();
                refresh.icon_only().tooltip("Refresh");
            });
        });
    }

    fn pickers(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Pickers", "ui.date_picker", |ui| {
            ui.field("Due").children(|ui| {
                ui.date_picker(&mut self.due).placeholder("Pick a day");
            });
            ui.field("Time zone").children(|ui| {
                ui.combobox(&mut self.zone, &ZONES).w_fill();
            });
            ui.field("Color").children(|ui| {
                ui.color_picker(&mut self.color.0);
            });
        });
    }

    fn overlays(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Overlays", "ui.popover", |ui| {
            ui.flow().gap(8).children(|ui| {
                let more = ui.button("Popover").outline().tooltip("Opens a popover").response();
                self.more = more.rect();
                ui.popover(&more).children(|ui| {
                    ui.text("Popover").font_semibold();
                    ui.text("Click outside or press Esc to close.").text_sm().muted();
                });
                let menu = ui.button("Menu").icon_end(IconName::ChevronDown).outline().response();
                ui.dropdown_menu(&menu).children(|ui| {
                    ui.menu_item("Duplicate").icon(IconName::Copy);
                    ui.menu_item("Download").icon(IconName::Download);
                    ui.menu_separator();
                    ui.menu_item("Delete").icon(IconName::Trash).danger();
                });
                if !self.in_page && ui.button("Dialog").outline().clicked() {
                    self.dialog_open = true;
                }
            });
            let t = ui.theme();
            let area = Style::column()
                .w_fill()
                .h(64)
                .justify_center()
                .items_center()
                .rounded(t.radius)
                .border(1, t.border);
            let (_, target) = ui.container(area).children_with_response(|ui| {
                ui.text("Right-click here").text_sm().muted();
            });
            ui.context_menu(&target).children(|ui| {
                ui.menu_item("Copy").icon(IconName::Copy).shortcut(Shortcut::command('c'));
                ui.menu_item("Rename").icon(IconName::Edit);
                ui.menu_separator();
                ui.menu_item("Delete").icon(IconName::Trash).danger();
            });
        });
        if self.in_page {
            return;
        }
        if std::mem::take(&mut self.dialog_open) {
            ui.open_dialog("delete");
        }
        ui.alert_dialog("delete", "Delete this file?")
            .description("The file is moved out of this folder. This cannot be undone.")
            .cancel("Cancel")
            .confirm("Delete")
            .danger();
    }

    fn shortcuts(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Shortcuts", "ui.kbd", |ui| {
            for (name, key) in [
                ("Search", 'k'),
                ("Copy", 'c'),
                ("Paste", 'v'),
                ("Undo", 'z'),
            ] {
                labelled(ui, name, |ui| {
                    ui.kbd(Shortcut::command(key));
                });
            }
        });
    }

    fn code(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Tabs", "ui.tabs", |ui| {
            ui.tabs(&mut self.file_tab, &[(0, "main.rs"), (1, "Cargo.toml")]);
            let t = ui.theme();
            let lines: &[&str] = match self.file_tab {
                0 => &[
                    "impl App for Counter {",
                    "    fn ui(&mut self, ui: &mut Ui) {",
                    "        ui.button(\"Click\");",
                    "    }",
                    "}",
                ],
                _ => &["[dependencies]", "cpui = \"0.1\""],
            };
            // As tall as the longer file, so that switching tabs changes nothing.
            let panel = Style::column().w_fill().h(124).p(12).gap(2).rounded(t.radius).bg(t.muted);
            ui.container(panel).children(|ui| {
                for line in lines {
                    ui.text(line).text_sm().mono();
                }
            });
        });
    }

    fn rendering(&mut self, ui: &mut Ui<'_>) {
        block(ui, "Rendering", "ui.number_input", |ui| {
            labelled(ui, "Threads", |ui| {
                ui.number_input(&mut self.threads, 1.0..=16.0).w(120).aria_label("Threads");
            });
            ui.column().w_fill().gap(8).children(|ui| {
                ui.radio(&mut self.redraw, 0, "Only what changed");
                ui.radio(&mut self.redraw, 1, "The whole window");
            });
        });
    }

    fn feedback(&mut self, ui: &mut Ui<'_>) {
        let api = if self.in_page {
            "ui.progress"
        } else {
            "ui.toast"
        };
        block(ui, "Feedback", api, |ui| {
            ui.flow().gap(8).children(|ui| {
                if ui.button("Upload").outline().small().clicked() {
                    self.upload = (self.upload + 20).min(100);
                    if !self.in_page {
                        let toast = ui.toast(format_args!("Uploading {}%", self.upload));
                        toast.description("scan-004.pdf").key("upload");
                    }
                }
                if ui.button("Reset").ghost().small().clicked() {
                    self.upload = 0;
                }
                if self.in_page {
                    return;
                }
                if ui.button("Save").outline().small().clicked() {
                    ui.toast("Saved").success();
                }
                if ui.button("Delete").outline().small().clicked() {
                    self.deleted += 3;
                    ui.toast(format_args!("Deleted {} files", self.deleted))
                        .key("deleted")
                        .action("Undo", Command::Undo);
                }
            });
            if ui.action(Command::Undo) {
                self.deleted = 0;
                ui.toast("Restored");
            }
            ui.column().w_fill().gap(10).children(|ui| {
                labelled(ui, "scan-004.pdf", |ui| {
                    ui.text(format_args!("{}%", self.upload)).text_sm().muted();
                });
                ui.progress(f64::from(self.upload) / 100.0).aria_label("Upload");
            });
            ui.flow().gap(6).children(|ui| {
                ui.badge("Draft");
                ui.badge("Synced").icon(IconName::Check);
                ui.badge("Shared");
            });
        });
    }
}
