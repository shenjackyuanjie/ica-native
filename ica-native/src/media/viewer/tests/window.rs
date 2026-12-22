use super::*;
use crate::{
    chat::history,
    media::viewer,
    model::{Chat, Message, Picture, Room},
    preferences,
};
use cpui::{App, Ui, Window};
use cpui_test::{Harness, Role, Setup};
use std::{
    fs,
    path::{Path, PathBuf},
};

const LAKE: &[u8] = include_bytes!("../../../app/demo/lake.png");

struct ViewerOnly(Chat);

impl App for ViewerOnly {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if ui.window() == Window::MAIN {
            ui.set_zoom(1.25);
            history::show(ui, &mut self.0);
        } else {
            self.0.viewer.observe_window(ui);
            viewer::show(ui, &mut self.0, ui.window());
        }
    }
}

fn open_viewer(mut chat: Chat) -> (Harness<ViewerOnly>, Window) {
    chat.rooms.push(Room {
        account: 1,
        id: 5,
        messages: vec![Message {
            id: 1,
            images: vec![Picture::local(LAKE)],
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut h = Harness::with(Setup::new().size(700, 560), ViewerOnly(chat));
    h.frame();
    let window = h.click(Role::Image, "消息图片").open_windows[0].0;
    h.ctx.set_windows(window, &[Window::MAIN, window]);
    h.settle();
    (h, window)
}

fn isolated_dir(case: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../target")
        .join(format!("viewer-window-{case}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("ica_native.toml"), "lang = \"zh-CN\"\n").unwrap();
    path
}

fn cleanup(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn saved_normal_size_is_kept_when_maximized_and_centered_inside_target_work_area() {
    let saved = ViewerWindow {
        width: 1080.0,
        height: 700.0,
        maximized: true,
    };
    let wide = Rect::new(100.0, 50.0, 1600.0, 1000.0);
    let (restored, at) = place(saved, Some(wide));
    assert_eq!(restored, saved);
    assert_eq!(at, Some((360.0, 200.0)));

    // 任务栏之后只剩 1024×700，且显示器在负坐标一侧：正常尺寸收进工作区，不能丢到屏外。
    let small = Rect::new(-1280.0, 40.0, 1024.0, 700.0);
    let (clamped, at) = place(saved, Some(small));
    assert_eq!(
        clamped,
        ViewerWindow {
            width: 1024.0,
            height: 700.0,
            maximized: true,
        }
    );
    assert_eq!(at, Some((-1280.0, 40.0)));

    // 坏记录回到可用默认值；小于最低窗口的屏幕仍保留最小可操作尺寸。
    let (fallback, at) = place(
        ViewerWindow {
            width: f32::NAN,
            height: 0.0,
            maximized: false,
        },
        None,
    );
    assert_eq!(fallback, ViewerWindow::default());
    assert_eq!(at, None);
    let (minimum, at) = place(
        ViewerWindow {
            width: 50.0,
            height: 20.0,
            maximized: false,
        },
        Some(wide),
    );
    assert_eq!(
        minimum,
        ViewerWindow {
            width: MIN_WIDTH,
            height: MIN_HEIGHT,
            maximized: false,
        }
    );
    assert_eq!(at, Some((700.0, 425.0)));
}

#[test]
fn viewer_window_geometry_reloads_from_synthetic_config_without_saving_maximized_frame() {
    let dir = isolated_dir("restart");
    let expected = ViewerWindow {
        width: 1080.0,
        height: 700.0,
        maximized: true,
    };
    let mut first = Chat::connecting();
    preferences::bind_storage(&mut first, Some(dir.clone()), false);
    assert_eq!(first.viewer.default_geometry(), ViewerWindow::default());
    let (mut h, window) = open_viewer(first);
    let first = &mut h.app.0;
    let image = first.viewer.get_mut(window).unwrap();
    image.remember_window(1080.0, 700.0, false);
    image.remember_window(1920.0, 1080.0, true);
    first.viewer.close(window, &mut first.preferences);
    let raw = fs::read_to_string(dir.join("ica_native.toml")).unwrap();
    let cfg: ica_config::IcaCfg = toml::from_str(&raw).unwrap();
    assert_eq!(cfg.cpui.viewer, Some(expected));
    assert!(!raw.contains("1920"), "最大化帧尺寸不能成为正常尺寸: {raw}");
    drop(h);

    let mut restarted = Chat::connecting();
    preferences::bind_storage(&mut restarted, Some(dir.clone()), false);
    assert_eq!(restarted.preferences.viewer_window(), Some(expected));
    assert_eq!(restarted.viewer.default_geometry(), expected);
    // 还原后调整正常尺寸，最大化标志随真实窗口状态清除。
    let (mut h, window) = open_viewer(restarted);
    let restarted = &mut h.app.0;
    restarted
        .viewer
        .get_mut(window)
        .unwrap()
        .remember_window(1200.0, 760.0, false);
    let updated = ViewerWindow {
        width: 1200.0,
        height: 760.0,
        maximized: false,
    };
    restarted.viewer.close(window, &mut restarted.preferences);
    drop(h);
    let mut third = Chat::connecting();
    preferences::bind_storage(&mut third, Some(dir.clone()), false);
    assert_eq!(third.viewer.default_geometry(), updated);
    cleanup(&dir);

    // 没有可用配置文件时不写真实配置；同一进程的重开仍从 Chat 里的内存状态恢复。
    let mut memory = Chat::connecting();
    preferences::bind_storage(&mut memory, None, false);
    let (mut h, window) = open_viewer(memory);
    let memory = &mut h.app.0;
    let image = memory.viewer.get_mut(window).unwrap();
    image.remember_window(1000.0, 720.0, false);
    image.remember_window(1600.0, 900.0, true);
    memory.viewer.close(window, &mut memory.preferences);
    assert_eq!(
        memory.viewer.default_geometry(),
        ViewerWindow {
            width: 1000.0,
            height: 720.0,
            maximized: true,
        }
    );
}

#[test]
fn closing_viewer_with_toolbar_saves_native_size_at_nondefault_ui_zoom() {
    let dir = isolated_dir("close");
    let mut chat = Chat::connecting();
    preferences::bind_storage(&mut chat, Some(dir.clone()), false);
    let (mut h, window) = open_viewer(chat);
    h.resize(900, 700);
    h.settle();
    assert!((h.app.0.viewer.get(window).unwrap().window_state().width - 900.0).abs() < 0.01);
    h.click(Role::Button, "关闭");
    h.settle();
    let raw = fs::read_to_string(dir.join("ica_native.toml")).unwrap();
    let cfg: ica_config::IcaCfg = toml::from_str(&raw).unwrap();
    let expected = ViewerWindow {
        width: 900.0,
        height: 700.0,
        maximized: false,
    };
    assert_eq!(cfg.cpui.viewer, Some(expected), "{raw}");
    drop(h);
    let mut reopened = Chat::connecting();
    preferences::bind_storage(&mut reopened, Some(dir.clone()), false);
    assert_eq!(reopened.viewer.default_geometry(), expected);
    cleanup(&dir);
}
