//! A settled frame allocates nothing.

#![allow(unsafe_code)] // The counting global allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeSet;

use cpui::{
    App, Color, Context, FillRule, Frame, Keymap, Offscreen, Path, Rect, Shortcut, Sizing,
    StrokeStyle, Style, Theme, Ui,
};

cpui::actions! {
    enum Command {
        Save = "save",
        Rescan = "rescan",
    }
}

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: forwards to the system allocator, only counting on this thread.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds the `GlobalAlloc::alloc` contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator (the system one) with `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller upholds the `GlobalAlloc::realloc` contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Installs the translations `translated_text_does_not_allocate` reads, once for the whole
/// program and before any test draws: installed while another test counts, they would change its
/// built-in text then, which allocates.
fn translations() {
    #[cfg(feature = "i18n")]
    {
        static INSTALLED: std::sync::Once = std::sync::Once::new();
        INSTALLED.call_once(|| {
            cpui::i18n::Translations::new()
                .add(
                    "en-US",
                    "title = Notes\nsave = Save\n    .tooltip = Save the note",
                )
                .install();
        });
    }
}

/// `CPUI_ALLOC_TRACE` prints a backtrace for each counted allocation.
fn count() {
    let _ = COUNTING.try_with(|on| {
        if on.get() {
            ALLOCATIONS.with(|n| n.set(n.get() + 1));
            on.set(false);
            if std::env::var_os("CPUI_ALLOC_TRACE").is_some() {
                let bt = std::backtrace::Backtrace::force_capture().to_string();
                let ours: Vec<&str> = bt.lines().filter(|l| l.contains("cpui")).take(8).collect();
                eprintln!("ALLOC\n{}", ours.join("\n"));
            }
            on.set(true);
        }
    });
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[derive(Default)]
struct Everything {
    tasks: Vec<&'static str>,
    count: u32,
    agree: bool,
    mode: u8,
    page: usize,
    name: String,
    input: Rect,
    frames: u64,
    /// Not displayed: changed text would need shaping again.
    saved: u32,
    selected: Option<u32>,
    picked: BTreeSet<u32>,
    sort: Option<cpui::Sort>,
    city: usize,
    card: cpui_render::Capture,
    path: Path,
    time: Option<cpui::Time>,
    amount: i32,
    /// Longer than most: its dots are kept from frame to frame.
    secret: String,
}

const CITIES: [(usize, &str); 4] = [(0, "北京"), (1, "Berlin"), (2, "Lisbon"), (3, "Oslo")];

impl App for Everything {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.frames += 1;
        if self.frames == 1 {
            ui.toast("已保存").description("所有更改都已写入磁盘。").persistent();
            self.tasks = vec!["写", "审", "发"];
        }
        ui.reorderable(&mut self.tasks, |task| *task).row().show(|ui, task, _| {
            ui.text(*task);
        });
        ui.set_action_enabled(Command::Rescan, self.saved > 0);
        // Set again each frame, unchanged.
        ui.set_title(format_args!("点了 {} 次", self.count));
        ui.set_badge(self.count);
        if ui.action(Command::Save) {
            self.saved += 1;
        }
        let muted = ui.theme().muted_foreground;
        ui.menu_bar().children(|ui| {
            ui.menu("文件").children(|ui| {
                ui.menu_item("保存").action(Command::Save);
            });
            ui.menu("帮助").children(|ui| {
                ui.menu_item("关于");
            });
        });
        ui.row().w_fill().h(100).gap(8).children(|ui| {
            ui.column().w(200).children(|ui| {
                ui.tree(&mut self.selected).selection(&mut self.picked).children(|tree| {
                    tree.item(1, "src").default_open(true).children(|tree| {
                        tree.item(2, "main.rs").show();
                        tree.item(3, "lib.rs").show();
                    });
                    tree.item(4, "README.md").show();
                });
            });
            let columns = [
                cpui::TableColumn::new("名称").sortable(),
                cpui::TableColumn::new("大小").w(600).sortable().resizable(),
            ];
            let table = ui.table(&columns, 50).h(100).sort(&mut self.sort);
            table.show(|row, i| {
                row.text(format_args!("文件 {i}"));
                row.text(i * 3);
            });
        });
        ui.container(Style::column().p(16.0).gap(10.0).w_fill()).children(|ui| {
            ui.heading("你好，CPUI");
            // Punctuation fonts decided from the text around them.
            ui.text("他说“你好”。");
            ui.text("中文——English “引用”");
            ui.text(format_args!("点了 {} 次", self.count)).text_color(muted);
            ui.row().gap(8).children(|ui| {
                if ui.button(format_args!("点击 {}", self.count)).clicked() {
                    self.count += 1;
                }
                ui.checkbox(&mut self.agree, "同意");
                ui.segmented(&mut self.mode).small().children(|group| {
                    group.item(0, "关闭");
                    group.item(1, "原生");
                });
                ui.icon(cpui::IconName::Folder);
                // Dashes that move each frame: the paths are copied and drawn again.
                let (path, offset) = (&mut self.path, self.frames as f32);
                ui.canvas(40, 16).paint(|p| {
                    path.clear();
                    path.move_to(2.0, 2.0).line_to(14.0, 14.0).line_to(2.0, 14.0).close();
                    p.fill_path(path, FillRule::EvenOdd, muted);
                    path.clear();
                    path.move_to(18.0, 8.0).line_to(38.0, 8.0);
                    let dashes = [4.0, 2.0];
                    p.stroke_path(path, StrokeStyle::new(2.0).dash(&dashes, offset), muted);
                });
                let refresh = ui.button("刷新").icon(cpui::IconName::Refresh);
                refresh.icon_only().tooltip("刷新");
                ui.button("保存").action(Command::Save);
                ui.button("重新扫描").action(Command::Rescan);
                ui.pagination(&mut self.page, 10);
                ui.breadcrumb().children(|path| {
                    path.item("主页");
                    path.current("设置");
                });
                ui.steps(1).children(|steps| {
                    steps.item("账户");
                    steps.item("资料").description("姓名和头像");
                });
                ui.spacer();
            });
            let t = ui.theme();
            let opened = ui.local("opened", || 0u32);
            ui.local_mut("opened", || 0u32, |n| *n = opened);
            let card =
                ui.row().p(8).rounded_md().bordered().overflow_hidden().hover(|s| s.bg(t.muted));
            card.focus_within(|s| s.ring(3, t.ring)).children(|ui| {
                ui.row().px(4).rounded_sm().bg(t.muted).overflow_hidden().children(|ui| {
                    ui.text("悬停时变色");
                });
            });
            ui.text("مرحبا بالعالم 2026، English").w_fill().selectable();
            let opened = ui
                .rich_text(|t| {
                    t.text("指派给 ");
                    t.tag("@alice", 1);
                    t.text("，见");
                    t.link("计划", 2);
                    t.text("，运行 ");
                    t.code("cargo test");
                    t.bold(" now").italic();
                    t.text(" مرحبا ");
                    t.link("بالعالم", 3);
                })
                .selectable()
                .clicked_key();
            self.saved += u32::from(opened.is_some());
            self.input = ui.text_input(&mut self.name).placeholder("输入文字").response().rect();
            let cities = ui.combobox(&mut self.city, &CITIES).placeholder("城市");
            cities.disabled_options(&[CITIES[1].0]);
            let mut closed = None;
            ui.tabs(&mut self.city, &CITIES).closable(&mut closed);
            ui.badge("Design").success().closable().closed();
            ui.time_input(&mut self.time);
            ui.number_input(&mut self.amount, 0..=100);
            ui.text_input(&mut self.secret).password();
        });
        ui.custom_area(7, Sizing::Fixed(200.0), Sizing::Fixed(80.0)).opaque();
        ui.scroll().style(Style::column().w_fill().h(120.0)).children(|ui| {
            for i in 0..20 {
                ui.text(format_args!("滚动区域第 {i} 行"));
            }
        });
        let list = ui.list(1000).estimated_row_height(16).h(32);
        list.row_key(|i| i).show(|ui, i| {
            ui.text(i);
        });
        ui.list(1000).row_height(24.0).style(Style::column().fill()).show(|ui, i| {
            ui.button(format_args!("第 {i} 行"));
        });
    }

    fn paint(&mut self, _key: u32, frame: &mut Frame<'_>, rect: Rect) {
        frame.rect(rect, Color::hex(0x202020));
        let card = Rect::new(rect.x + 10.0, rect.y + 10.0, 50.0, 30.0);
        frame.rounded(card, 4.0, Color::hex(0x3080ff));
        // Faded, then zoomed, as a dialog is when it opens.
        frame.capture_into(card, &mut self.card);
        frame.blend(&self.card, 4.0, 0.5, 1.0);
        frame.blend(&self.card, 4.0, 0.5, 0.96);
    }
}

fn center(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

#[test]
fn steady_frames_do_not_allocate() {
    translations();
    let mut renderer = Offscreen::new(800.0, 600.0, 2.0).unwrap();
    let mut ctx = Context::new(Theme::light());
    ctx.set_keymap(Keymap::new().bind("mod-s", Command::Save).bind("f5", Command::Rescan));
    let mut app = Everything {
        name: "已有内容 שלום".into(),
        selected: Some(2),
        picked: [2, 3].into_iter().collect(),
        sort: Some(cpui::Sort::descending(1)),
        secret: "x".repeat(80),
        ..Everything::default()
    };

    for _ in 0..3 {
        ctx.frame(&mut renderer, &mut app);
    }
    ctx.input.pointer = Some(center(app.input));
    ctx.input.pressed = true;
    ctx.frame(&mut renderer, &mut app);
    ctx.input.released = true;
    ctx.frame(&mut renderer, &mut app);
    ctx.input.pointer = Some((400.0, 500.0));
    ctx.input.scroll = 2400.0;
    ctx.input.shortcuts.push(Shortcut::command('s'));
    for _ in 0..5 {
        ctx.frame(&mut renderer, &mut app);
    }

    // Check that the counter counts.
    COUNTING.with(|on| on.set(true));
    std::hint::black_box(Box::new(1u64));
    COUNTING.with(|on| on.set(false));
    assert_eq!(ALLOCATIONS.with(Cell::get), 1);
    ALLOCATIONS.with(|n| n.set(0));

    let points = [
        center(app.input),
        (400.0, 500.0),
        (60.0, 90.0),
        (10.0, 10.0),
    ];
    let mut outputs = Vec::with_capacity(16);
    COUNTING.with(|on| on.set(true));
    for i in 0..16 {
        ctx.input.pointer = Some(points[i % points.len()]);
        if i % 4 == 0 {
            ctx.input.shortcuts.push(Shortcut::command('s'));
        }
        outputs.push(ctx.frame(&mut renderer, &mut app));
    }
    COUNTING.with(|on| on.set(false));

    let allocations = ALLOCATIONS.with(Cell::get);
    assert!(
        outputs.iter().all(|o| o.drawn),
        "offscreen drawing always completes"
    );
    assert!(outputs.iter().all(|o| o.ime), "the input should keep focus");
    assert_eq!(app.saved, 5, "each ⌘S saves once");
    assert_eq!(
        allocations, 0,
        "{allocations} allocations in 16 frames after settling"
    );
}

/// More lines of text than the renderer keeps shaped at once.
struct Lines(u32);

impl App for Lines {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.0 += 1;
        // A background that changes makes every frame draw all of the text.
        let bg = Color::hex(if self.0.is_multiple_of(2) {
            0xffffff
        } else {
            0xfefefe
        });
        ui.row().flex_wrap().w_fill().bg(bg).children(|ui| {
            for i in 0..700 {
                ui.text(format_args!("n{i}"));
            }
        });
    }
}

#[test]
fn drawing_more_lines_than_are_kept_shaped_does_not_allocate() {
    let mut renderer = Offscreen::new(1600.0, 1200.0, 1.0).unwrap();
    let mut ctx = Context::new(Theme::light());
    let mut app = Lines(0);
    for _ in 0..8 {
        ctx.frame(&mut renderer, &mut app);
    }
    ALLOCATIONS.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    for _ in 0..8 {
        ctx.frame(&mut renderer, &mut app);
    }
    COUNTING.with(|on| on.set(false));
    let allocations = ALLOCATIONS.with(Cell::get);
    assert_eq!(allocations, 0, "{allocations} allocations in 8 frames");
}

/// A combobox with its list open on a typed query.
#[derive(Default)]
struct Searching {
    city: usize,
    field: Rect,
}

impl App for Searching {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.container(Style::column().p(16.0)).children(|ui| {
            let combobox = ui.combobox(&mut self.city, &CITIES).w(200);
            self.field = combobox.response().rect();
        });
    }
}

#[test]
fn an_open_combobox_filtering_by_a_query_does_not_allocate() {
    translations();
    let mut renderer = Offscreen::new(400.0, 300.0, 2.0).unwrap();
    let mut ctx = Context::new(Theme::light());
    let mut app = Searching::default();
    ctx.frame(&mut renderer, &mut app);
    ctx.input.pointer = Some(center(app.field));
    ctx.input.pressed = true;
    ctx.frame(&mut renderer, &mut app);
    ctx.input.released = true;
    ctx.frame(&mut renderer, &mut app);
    ctx.input.text.push_str("li");
    for _ in 0..5 {
        ctx.frame(&mut renderer, &mut app);
    }
    let list = |ctx: &Context| {
        let nodes = ctx.accessibility().nodes;
        let options =
            nodes.iter().filter(|(_, n)| n.role() == cpui::accesskit::Role::ListBoxOption);
        options.filter_map(|(_, n)| n.label().map(str::to_owned)).collect::<Vec<_>>()
    };
    assert_eq!(list(&ctx), ["Berlin", "Lisbon"], "open and filtered");

    // Over the options, and off the list.
    let below = app.field.bottom();
    let points = [(60.0, below + 20.0), (60.0, below + 50.0), (380.0, 280.0)];
    ALLOCATIONS.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    for i in 0..12 {
        ctx.input.pointer = Some(points[i % points.len()]);
        ctx.frame(&mut renderer, &mut app);
    }
    COUNTING.with(|on| on.set(false));
    let allocations = ALLOCATIONS.with(Cell::get);
    assert_eq!(list(&ctx).len(), 2, "still open");
    assert_eq!(
        allocations, 0,
        "{allocations} allocations in 12 frames after settling"
    );
}

/// Translated text in every frame.
#[cfg(feature = "i18n")]
struct Translated;

#[cfg(feature = "i18n")]
impl App for Translated {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.container(Style::column().p(16.0).gap(8.0)).children(|ui| {
            ui.heading(cpui::t!("title"));
            ui.button(cpui::t!("save")).tooltip(cpui::t!("save.tooltip"));
        });
    }
}

#[cfg(feature = "i18n")]
#[test]
fn translated_text_does_not_allocate() {
    translations();
    let mut renderer = Offscreen::new(400.0, 300.0, 2.0).unwrap();
    let mut ctx = Context::new(Theme::light());
    let mut app = Translated;
    let points = [(30.0, 30.0), (200.0, 200.0), (40.0, 70.0)];
    for point in points {
        ctx.input.pointer = Some(point);
        ctx.frame(&mut renderer, &mut app);
    }
    ALLOCATIONS.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    for i in 0..12 {
        ctx.input.pointer = Some(points[i % points.len()]);
        ctx.frame(&mut renderer, &mut app);
    }
    COUNTING.with(|on| on.set(false));
    let allocations = ALLOCATIONS.with(Cell::get);
    assert_eq!(allocations, 0, "{allocations} allocations in 12 frames");
}

#[derive(Default)]
struct OpenSubmenu;

impl App for OpenSubmenu {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.menu_bar().children(|ui| {
            ui.menu("File").children(|ui| {
                ui.menu_item("New");
                ui.submenu("Recent").children(|ui| {
                    ui.menu_item("main.rs");
                    ui.menu_item("lib.rs");
                });
            });
        });
    }
}

#[test]
fn an_open_submenu_does_not_allocate() {
    translations();
    let mut renderer = Offscreen::new(600.0, 300.0, 2.0).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.0,
        ..Theme::light()
    });
    let mut app = OpenSubmenu;
    ctx.frame(&mut renderer, &mut app);
    let find = |ctx: &Context, label: &str| {
        let nodes = ctx.accessibility().nodes;
        let (_, node) = nodes
            .iter()
            .find(|(_, n)| n.role() == cpui::accesskit::Role::MenuItem && n.label() == Some(label))
            .unwrap();
        let b = node.bounds().unwrap();
        (((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
    };
    ctx.input.pointer = Some(find(&ctx, "File"));
    (ctx.input.pressed, ctx.input.down) = (true, true);
    ctx.frame(&mut renderer, &mut app);
    (ctx.input.released, ctx.input.down) = (true, false);
    ctx.frame(&mut renderer, &mut app);
    ctx.input.pointer = Some(find(&ctx, "Recent"));
    for _ in 0..4 {
        ctx.frame(&mut renderer, &mut app);
    }
    let item_a = find(&ctx, "main.rs");
    let item_b = find(&ctx, "lib.rs");
    for at in [item_a, item_b, item_a, item_b] {
        ctx.input.pointer = Some(at);
        ctx.frame(&mut renderer, &mut app);
    }

    ALLOCATIONS.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    for i in 0..12 {
        ctx.input.pointer = Some(if i % 2 == 0 { item_a } else { item_b });
        ctx.frame(&mut renderer, &mut app);
    }
    COUNTING.with(|on| on.set(false));
    let allocations = ALLOCATIONS.with(Cell::get);
    assert_eq!(
        allocations, 0,
        "{allocations} allocations in 12 frames with open submenu"
    );
}

struct DragDemo {
    source: Rect,
    target: Rect,
}

impl App for DragDemo {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.row().p(16).gap(16).children(|ui| {
            let src = ui.button("Tab A").response();
            self.source = src.rect();
            ui.drag_source(&src, || 42_u32);
            let dst = ui.button("Tab B").response();
            self.target = dst.rect();
            let _ = ui.drop_target::<u32>(&dst).hovered();
        });
        if ui.drag_payload::<u32>().is_some() {
            ui.drag_preview(|ui| {
                ui.text("Tab A");
            });
        }
    }
}

#[test]
fn active_drag_motion_does_not_allocate() {
    translations();
    let mut renderer = Offscreen::new(400.0, 200.0, 2.0).unwrap();
    let mut ctx = Context::new(Theme {
        motion: 0.0,
        ..Theme::light()
    });
    let mut app = DragDemo {
        source: Rect::new(0.0, 0.0, 0.0, 0.0),
        target: Rect::new(0.0, 0.0, 0.0, 0.0),
    };
    ctx.frame(&mut renderer, &mut app);
    let src = center(app.source);
    let dst = center(app.target);
    ctx.input.pointer = Some(src);
    (ctx.input.pressed, ctx.input.down) = (true, true);
    ctx.frame(&mut renderer, &mut app);
    // Cross the drag threshold and warm up the preview overlay.
    for at in [dst, (dst.0 + 4.0, dst.1 + 4.0), dst] {
        ctx.input.pointer = Some(at);
        ctx.frame(&mut renderer, &mut app);
    }

    ALLOCATIONS.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    for i in 0..12 {
        ctx.input.pointer = Some((dst.0 + (i % 3) as f32 * 4.0, dst.1));
        ctx.frame(&mut renderer, &mut app);
    }
    COUNTING.with(|on| on.set(false));
    let allocations = ALLOCATIONS.with(Cell::get);
    assert_eq!(
        allocations, 0,
        "{allocations} allocations in 12 frames while dragging"
    );
}
