use std::ffi::OsString;
use std::path::Path;

use crate::model::Mode;

use super::restart_args;

#[test]
fn restart_preserves_the_active_mode_instead_of_reopening_default_bridge() {
    let config = Path::new("changed.toml");
    let original = [OsString::from("--config"), OsString::from("initial.toml")];
    assert_eq!(
        restart_args(Mode::Demo, Some(config), original.clone()),
        ["--offline"]
    );
    assert_eq!(
        restart_args(Mode::Live, Some(config), original),
        ["--config", "changed.toml"]
    );
    let readonly = [OsString::from("--offline"), OsString::from("sample.db")];
    assert_eq!(
        restart_args(Mode::ReadOnly, None, readonly.clone()),
        readonly
    );
}

#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
#[test]
fn about_update_result_survives_closing_and_reopening_preferences() {
    use cpui::Shortcut;
    use cpui_test::{Harness, Role, Setup};

    let mut h = Harness::with(Setup::new().size(1160, 800), crate::App::default());
    h.shortcut(Shortcut::command(','));
    h.click(Role::RadioButton, "关于");
    h.get(Role::Label, "尚未检查更新");
    h.get(Role::Button, "检查更新");
    assert!(h.app.chat.preferences.updater.pending.is_none());

    // 模拟受控的检查结果，不访问网络；关闭偏好页后才交付结果。
    let (send, receive) = std::sync::mpsc::channel();
    let updater = &mut h.app.chat.preferences.updater;
    updater.state = super::State::Checking;
    updater.pending = Some(receive);
    h.click(Role::Button, "取消");
    h.settle();
    assert!(h.find(Role::RadioButton, "关于").is_none());
    send.send(Ok(super::Event::Checked(None))).unwrap();
    h.shortcut(Shortcut::command(','));
    h.settle();
    h.click(Role::RadioButton, "关于");
    h.get(Role::Label, "当前已是本通道的最新版本");
    h.get(Role::Button, "检查更新");
    assert!(h.app.chat.preferences.updater.pending.is_none());
}
