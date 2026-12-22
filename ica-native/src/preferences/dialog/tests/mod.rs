use std::fs;
use std::path::{Path, PathBuf};

use cpui::{Shortcut, Window};
use cpui_test::{Harness, Role, Setup};

use crate::App;
use crate::model::Room;

mod appearance;
mod apply;
mod cache_overview;
mod cursor;
mod layout;
mod tooltips;

#[test]
fn popping_out_preferences_uses_the_main_window_icon() {
    let mut h = Harness::with(Setup::new().size(920, 680), App::default());
    let icon = crate::startup_options(&h.app)
        .icon
        .expect("主窗应加载内嵌图标");
    h.shortcut(Shortcut::command(','));
    h.settle();
    let frame = h.click(Role::Button, "在独立窗口中打开");
    let [(window, options)] = frame.open_windows.as_slice() else {
        panic!("应发出一条创建独立偏好窗的请求");
    };
    assert_eq!(*window, crate::preferences::window());
    assert!(
        options.icon.as_ref() == Some(&icon),
        "独立偏好窗的建窗请求应携带主窗图标"
    );
}

fn isolated_dir(case: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("preferences-dialog-{case}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("ica_native.toml"), "lang = \"zh-CN\"\n").unwrap();
    path
}

fn cleanup(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

fn app_with_config(dir: &Path) -> App {
    let mut app = App::default();
    app.chat.rooms = vec![Room {
        id: 1,
        name: "演示".into(),
        ..Room::default()
    }];
    super::super::storage::bind(&mut app.chat, Some(dir.to_path_buf()), false);
    app
}

fn saved(dir: &Path) -> ica_config::IcaCfg {
    let text = fs::read_to_string(dir.join("ica_native.toml")).unwrap();
    toml::from_str(&text).unwrap()
}

fn open_popped(h: &mut Harness<App>) -> Window {
    h.shortcut(Shortcut::command(','));
    h.settle();
    let pop = h
        .click(cpui_test::Role::Button, "在独立窗口中打开")
        .open_windows[0]
        .0;
    assert_eq!(pop, crate::preferences::window());
    let both = [Window::MAIN, pop];
    h.ctx.set_windows(Window::MAIN, &both);
    h.settle();
    h.ctx.set_windows(pop, &both);
    h.settle();
    pop
}

fn close_popped(h: &mut Harness<App>, pop: Window) {
    let _ = pop;
    h.ctx.set_windows(Window::MAIN, &[Window::MAIN]);
    h.settle();
}
