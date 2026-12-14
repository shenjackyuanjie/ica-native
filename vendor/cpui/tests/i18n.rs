//! Translations in Fluent files: lookup, fallback, checks, and the language switch that the
//! framework's own text follows.

#![cfg(feature = "i18n")]

use std::sync::Mutex;

use cpui::accesskit::Role;
use cpui::i18n::Translations;
use cpui::{App, Context, Offscreen, Theme, Ui, t};

/// The translations are shared by the process; tests take turns.
static TURN: Mutex<()> = Mutex::new(());

const EN: &str = "\
title = Notes
save = Save
    .tooltip = Save the note
files = { $count ->
    [one] One file
   *[other] { $count } files
}
only-english = Only in English
";

const ZH: &str = "\
title = 笔记
save = 保存
    .tooltip = 保存笔记
files = { $count } 个文件
";

fn install() {
    Translations::new().add("en-US", EN).add("zh-CN", ZH).install();
}

#[test]
fn messages_follow_the_language() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    install();
    assert!(cpui::i18n::set_language("en-US"));
    assert_eq!(t!("title").to_string(), "Notes");
    assert_eq!(t!("save.tooltip").to_string(), "Save the note");
    assert_eq!(t!("files", count = 1).to_string(), "One file");
    assert_eq!(t!("files", count = 4).to_string(), "4 files");
    assert!(cpui::i18n::set_language("zh-Hans-CN"));
    assert_eq!(cpui::i18n::language().as_deref(), Some("zh-CN"));
    assert_eq!(t!("files", count = 4).to_string(), "4 个文件");
    // Missing in Chinese: the source language; missing everywhere: the id.
    assert_eq!(t!("only-english").to_string(), "Only in English");
    assert_eq!(t!("no-such-message").to_string(), "no-such-message");
    // No such language: the current one stays.
    assert!(!cpui::i18n::set_language("fr-FR"));
    assert_eq!(cpui::i18n::language().as_deref(), Some("zh-CN"));
    assert_eq!(cpui::i18n::languages(), ["en-US", "zh-CN"]);
}

#[test]
fn check_reports_what_does_not_match() {
    let problems = Translations::new()
        .add("en-US", "save = Save\nopen = Open { $name }\nbroken")
        .add("zh-CN", "save = 保存\nopen = 打开 { $path }\nextra = 多余")
        .check();
    assert_eq!(problems.len(), 3, "{problems:#?}");
    assert!(problems[0].starts_with("en-US: line 3: "), "{problems:#?}");
    assert!(problems.contains(&"zh-CN: extra is not in en-US".to_owned()));
    assert!(problems.contains(&"zh-CN: open uses $path, en-US uses $name".to_owned()));
    let missing = Translations::new().add("en-US", EN).add("zh-CN", ZH).check();
    assert_eq!(missing, ["zh-CN: only-english is missing"]);
}

/// An alert dialog, whose buttons are the framework's text, and a translated title.
struct Dialog {
    switch_to: Option<&'static str>,
}

impl App for Dialog {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Some(tag) = self.switch_to.take() {
            ui.set_language(tag);
        }
        ui.heading(t!("title"));
        ui.open_dialog("discard");
        let _ = ui.alert_dialog("discard", t!("save")).confirmed();
    }
}

fn labels(ctx: &Context, role: Role) -> Vec<String> {
    let nodes = ctx.accessibility().nodes;
    let mut labels: Vec<String> = nodes
        .iter()
        .filter(|(_, n)| n.role() == role)
        .filter_map(|(_, n)| n.label().map(str::to_owned))
        .collect();
    labels.sort();
    labels
}

#[test]
fn the_framework_text_switches_with_the_language() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    install();
    let mut r = Offscreen::new(500.0, 300.0, 1.0).unwrap();
    let mut ctx = Context::new(Theme::light());
    let mut app = Dialog {
        switch_to: Some("en-US"),
    };
    ctx.frame(&mut r, &mut app);
    ctx.frame(&mut r, &mut app);
    assert_eq!(labels(&ctx, Role::Button), ["Cancel", "OK"]);
    app.switch_to = Some("zh-CN");
    ctx.frame(&mut r, &mut app);
    ctx.frame(&mut r, &mut app);
    assert_eq!(labels(&ctx, Role::Button), ["取消", "确定"]);
    assert_eq!(ctx.locale(), cpui::Locale::zh_cn());
    // Installing again, as at startup, also sets the framework's text.
    Translations::new().add("zh-CN", ZH).install();
    ctx.set_locale(cpui::Locale::en());
    ctx.frame(&mut r, &mut app);
    ctx.frame(&mut r, &mut app);
    assert_eq!(ctx.locale(), cpui::Locale::zh_cn());
}

#[test]
fn the_example_translations_are_complete() {
    let problems = Translations::new()
        .add("en-US", include_str!("../examples/locales/en-US/app.ftl"))
        .add("zh-CN", include_str!("../examples/locales/zh-CN/app.ftl"))
        .check();
    assert_eq!(problems, Vec::<String>::new());
}
