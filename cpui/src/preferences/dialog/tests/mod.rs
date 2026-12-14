use std::fs;
use std::path::{Path, PathBuf};

use cpui::{Shortcut, Window};
use cpui_test::Harness;

use crate::App;
use crate::model::Room;

mod apply;
mod cursor;
mod layout;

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
