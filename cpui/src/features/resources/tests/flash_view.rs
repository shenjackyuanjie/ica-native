//! 闪传目录布局与缩略图查看器的离屏回归。

use crate::App;
use crate::features::resources::Tool;
use crate::features::resources::browse::FlashEntry;
use cpui::{Bitmap, Key, Shortcut, Window};
use cpui_test::{Harness, Role, Setup};

#[test]
fn flash_view_menu_and_zoom_are_independent_and_preview_pages_past_the_viewport() {
    let mut app = App::default();
    let browse = &mut app.chat.resources.browse;
    browse.fileset = Some("synthetic-fileset".into());
    let entry = |name: String, is_dir| FlashEntry {
        cli_fileid: name.clone(),
        name,
        is_dir,
        file_size: Default::default(),
        extra: Default::default(),
    };
    browse.files = vec![entry("首项.png".into(), false), entry("收集".into(), true)];
    browse
        .files
        .extend((0..30).map(|index| entry(format!("资料 {index}.txt"), false)));
    browse.files.push(entry("末项.png".into(), false));
    browse.flash_thumbnails.seed_tile(
        0,
        Bitmap::from_rgba(192, 144, vec![255; 192 * 144 * 4]).unwrap(),
    );
    let flash = Tool::Flash.window();
    let mut h = Harness::with(Setup::new().size(680, 500), app);
    h.ctx.set_windows(flash, &[Window::MAIN, flash]);
    h.settle();

    let size = |h: &Harness<App>| h.get(Role::Image, "首项.png的缩略图").rect().w;
    let details = size(&h);
    let choose = |h: &mut Harness<App>, label| {
        h.click(Role::Button, "查看");
        h.settle();
        h.click(Role::MenuItem, label);
        h.settle();
        size(h)
    };
    let small = choose(&mut h, "小图");
    let medium = choose(&mut h, "中图");
    let large = choose(&mut h, "大图");
    assert!(details < small && small < medium && medium < large);
    assert!(
        h.find(Role::Label, "末项.png").is_none(),
        "末项须位于已构建行之外"
    );

    let global_before = h.ctx.theme().font_size;
    h.shortcut(Shortcut::command('=').shift());
    h.settle();
    let after_shortcut = size(&h);
    let global_after = h.ctx.theme().font_size;
    assert!(global_after > global_before && after_shortcut > large);
    let center = h.get(Role::Image, "首项.png的缩略图").center();
    // 普通滚轮用于浏览；带 Ctrl 时改为缩小，首项保持可点击。
    h.hold_command(true);
    h.scroll_at(center, 0.0, 80.0);
    h.hold_command(false);
    h.settle();
    let after_wheel = size(&h);
    assert!(after_wheel < after_shortcut);
    assert!((h.ctx.theme().font_size - global_after).abs() < f32::EPSILON);
    h.shortcut(Shortcut::command('-'));
    h.settle();
    assert!(size(&h) < after_wheel);
    assert!((h.ctx.theme().font_size - global_before).abs() < f32::EPSILON);
    h.click(Role::Button, "查看");
    h.settle();
    assert_eq!(
        h.get(Role::MenuItem, "大图").node.description(),
        Some("当前视图")
    );
    h.key(Key::Escape);
    h.settle();

    let center = h.get(Role::Image, "首项.png的缩略图").center();
    h.click_at(center);
    h.settle();
    h.get(Role::Label, "1 / 2");
    h.get(Role::Image, "首项.png的缩略图");
    h.key(Key::Right);
    h.get(Role::Label, "末项.png");
    h.get(Role::Label, "2 / 2");
    h.get(Role::Label, "无可用缩略图");
    h.click(Role::Button, "上一张");
    h.get(Role::Label, "1 / 2");
    let closing = h.key(Key::Escape);
    assert!(!closing.request_close);
    assert!(!closing.close_window);
    h.settle();
    h.get(Role::Button, "查看");
    let center = h.get(Role::Image, "首项.png的缩略图").center();
    h.scroll_at(center, 0.0, 5_000.0);
    h.settle();
    h.get(Role::Label, "末项.png");
}
