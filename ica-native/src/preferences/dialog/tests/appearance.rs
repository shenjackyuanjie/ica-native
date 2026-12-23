use cpui::{Key, Shortcut};
use cpui_test::{Harness, Role, Setup};

use crate::App;

#[test]
fn selected_theme_opens_its_palette_without_requiring_the_arrow() {
    let mut h = Harness::with(Setup::new().size(960, 900), App::default());
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "外观");
    h.click(Role::RadioButton, "深色");
    h.settle();
    assert!(
        h.find(Role::MenuItem, "ICA 黑").is_none(),
        "首次点击只切换主题"
    );
    h.click(Role::RadioButton, "深色");
    h.settle();
    h.get(Role::MenuItem, "ICA 黑");
    h.click(Role::Button, "深色配色");
    h.settle();
    assert_eq!(
        h.all(Role::MenuItem)
            .iter()
            .filter(|item| item.name() == Some("ICA 黑"))
            .count(),
        1,
        "切换到三角入口时不叠出两个配色菜单"
    );
    h.click(Role::MenuItem, "ICA 黑");
    h.settle();
    h.get(Role::Label, "ICA 黑");
    assert!(h.find(Role::MenuItem, "ICA 黑").is_none());

    h.click(Role::Button, "浅色配色");
    h.settle();
    h.click(Role::MenuItem, "ICA 白");
    h.settle();
    h.get(Role::Label, "ICA 白");
}

#[test]
fn about_changelog_can_collapse_and_expand_each_version() {
    let mut h = Harness::with(Setup::new().size(1100, 900), App::default());
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "关于");
    h.settle();
    let opened = h.all(Role::Heading).len();
    let versions: Vec<_> = h
        .all(Role::Button)
        .iter()
        .filter_map(|entry| {
            entry
                .name()
                .filter(|name| name.starts_with("[Unreleased]") || name.starts_with("[0."))
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(versions.len(), 2);
    let latest = &versions[0];
    let previous = &versions[1];
    h.click(Role::Button, latest);
    h.settle();
    let collapsed = h.all(Role::Heading).len();
    assert!(collapsed < opened, "最新的非空章节默认展开");

    h.click(Role::Button, previous);
    h.settle();
    assert!(h.all(Role::Heading).len() > collapsed, "旧版本可单独展开");
    h.key(Key::Escape);
    h.settle();
    assert!(h.find(Role::Button, previous).is_none());
}
