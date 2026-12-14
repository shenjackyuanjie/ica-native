use cpui::Window;

use crate::desktop::stays_in_tray;

/// 关闭主窗口后驻留托盘的条件：偏好允许、图标已在托盘、且关的是主窗口。
#[test]
fn main_window_stays_in_tray_only_with_an_icon_and_the_tray_preference() {
    assert!(stays_in_tray(Window::MAIN, false, true));
    assert!(!stays_in_tray(Window::MAIN, true, true));
    assert!(!stays_in_tray(Window::MAIN, false, false));
    assert!(!stays_in_tray(Window::named("chat"), false, true));
}
