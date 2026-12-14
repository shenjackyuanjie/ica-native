//! Windows 托盘驻留与会话窗口抖动。

#[cfg(all(test, windows))]
#[path = "desktop/tests/tray.rs"]
mod tests;
#[cfg(windows)]
#[path = "desktop/tray.rs"]
mod tray;

use crate::ica::BridgeEvent;
use crate::model::Chat;
use cpui::{AppControl, Ui, Window};

use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Desktop {
    pub shake_until: Option<Instant>,
    /// 用户关闭了主窗口，等 `update` 把它藏进托盘。
    #[cfg(windows)]
    hide_on_close: bool,
    /// 托盘图标被点击时用它唤醒应用。
    #[cfg(windows)]
    waker: Option<cpui::Waker>,
    /// 托盘图标；`None` 表示没有可用的后台入口。
    #[cfg(windows)]
    tray: Option<tray::Tray>,
    /// 注册失败后不再重试，关闭主窗口直接退出。
    #[cfg(windows)]
    failed: bool,
    /// 托盘菜单文案，跟随界面语言。
    #[cfg(windows)]
    labels: (&'static str, &'static str),
}

impl Desktop {
    pub fn update(&mut self, app: &mut AppControl<'_>) {
        #[cfg(windows)]
        self.tray_update(app);
        #[cfg(not(windows))]
        let _ = app;
    }

    /// 关闭主窗口时按偏好留在托盘；其他窗口和 `quit_on_close` 照常关闭。
    pub fn close_requested(&mut self, window: Window, quit_on_close: bool) -> bool {
        #[cfg(windows)]
        {
            let icon = self.tray.as_ref().is_some_and(tray::Tray::icon_visible);
            if stays_in_tray(window, quit_on_close, icon)
                && let Some(waker) = &self.waker
            {
                self.hide_on_close = true;
                waker.wake();
                return false;
            }
        }
        #[cfg(not(windows))]
        let _ = (window, quit_on_close);
        true
    }

    /// 主窗每帧同步托盘：菜单文案、图标开关和唤醒器。
    #[cfg(windows)]
    pub fn integrate(&mut self, ui: &mut Ui<'_>, live: bool, quit_on_close: bool) {
        // 单元测试跑模拟 Bridge，不注册真实的系统托盘。
        if cfg!(test) {
            return;
        }
        let tr = crate::i18n::text(ui);
        let labels = (tr.tray_open, tr.tray_quit);
        self.waker.get_or_insert_with(|| ui.waker());
        // 只有真实 Bridge 已有可用房间才驻留；启动页和离线体验按 X 直接退出。
        let want = live && !quit_on_close;
        if let Some(tray) = &self.tray {
            if self.labels != labels {
                tray.set_labels(labels);
            }
            tray.set_enabled(want);
        } else if want && !self.failed {
            // 注册失败就没有后台入口：关闭主窗口时正常退出。
            match tray::Tray::start(ui.waker(), labels, crate::startup::icon()) {
                Some(tray) => self.tray = Some(tray),
                None => self.failed = true,
            }
        }
        self.labels = labels;
    }

    /// 落地隐藏/恢复请求，并保证隐藏期间一定有托盘入口。
    #[cfg(windows)]
    fn tray_update(&mut self, app: &mut AppControl<'_>) {
        if self.tray.as_ref().is_some_and(tray::Tray::take_quit) {
            app.quit();
            return;
        }
        let icon = self.tray.as_ref().is_some_and(tray::Tray::icon_visible);
        let hidden = !app.is_window_visible(Window::MAIN);
        match std::mem::take(&mut self.hide_on_close) && icon {
            true => app.hide_window(Window::MAIN),
            // 图标丢了就不许留在后台。
            false if hidden && !icon => app.show_window(Window::MAIN),
            false => {}
        }
        if self.tray.as_ref().is_some_and(tray::Tray::take_reopen) {
            app.focus_window(Window::MAIN);
        }
    }

    pub fn reset(&mut self, _account: usize, _removed: bool) {}

    pub fn trigger_shake(&mut self) {
        self.shake_until = Some(Instant::now() + Duration::from_millis(450));
    }

    pub fn shake_offset(&mut self, ui: &mut Ui<'_>, reduce_motion: bool) -> f32 {
        if reduce_motion {
            self.shake_until = None;
            return 0.0;
        }
        let Some(until) = self.shake_until else {
            return 0.0;
        };
        let now = Instant::now();
        if now >= until {
            self.shake_until = None;
            return 0.0;
        }
        ui.request_repaint_after(Duration::from_millis(24));
        let rem = until.saturating_duration_since(now).as_millis() as f32;
        (rem / 24.0).sin() * 6.0
    }
}

/// 关闭主窗口后是否留在托盘：仅主窗、偏好要求驻留、且托盘图标已在托盘里。
#[cfg(windows)]
fn stays_in_tray(window: Window, quit_on_close: bool, icon: bool) -> bool {
    window == Window::MAIN && !quit_on_close && icon
}

pub fn on_event(_chat: &mut Chat, _uin: i64, _event: &BridgeEvent) {}

pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    #[cfg(windows)]
    if ui.window() == Window::MAIN {
        let live = chat.bridge.is_some() && chat.rooms.iter().any(|room| room.account != 0);
        let quit_on_close = chat.preferences.reading().quit_on_close;
        chat.desktop.integrate(ui, live, quit_on_close);
    }
    #[cfg(not(windows))]
    let _ = (ui, chat);
}
