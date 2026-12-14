use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32};

use cpui::Waker;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW,
};

use crate::app::desktop::Snapshot;
use crate::app::desktop::tray::{Labels, Shared, open};

fn shared() -> Arc<Shared> {
    Arc::new(Shared {
        hwnd: AtomicIsize::new(0),
        icon: AtomicBool::new(false),
        want: AtomicBool::new(true),
        reopen: AtomicBool::new(false),
        quit: AtomicBool::new(false),
        hicon: AtomicIsize::new(0),
        taskbar: AtomicU32::new(0),
        tip: std::sync::Mutex::new(None),
        unread: std::sync::Mutex::new(Snapshot::default()),
        pick: std::sync::Mutex::new(None),
        balloon: std::sync::Mutex::new(None),
        notice: std::sync::Mutex::new(None),
        picked: std::sync::Mutex::new(None),
        labels: std::sync::Mutex::new(Labels::default()),
        waker: Waker::new(|| {}),
    })
}

fn user_data(hwnd: HWND) -> isize {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
}

/// 注销后换账号重建托盘：窗口类全进程只注册一次，每个窗口各认各的共享状态，
/// 没有只能用一次的全局状态；旧连接收窗不影响新连接，新连接也能反复建起来。
#[test]
fn reopened_tray_window_owns_its_own_state() {
    let first = shared();
    let second = shared();
    let (one, icon_one, owned_one) = open(&first, None).expect("首个托盘窗口");
    let (two, icon_two, owned_two) = open(&second, None).expect("换账号后的托盘窗口");
    assert_ne!(one, two);
    assert_eq!(user_data(one), Arc::as_ptr(&first) as isize);
    assert_eq!(user_data(two), Arc::as_ptr(&second) as isize);
    // 旧连接退出：只收掉自己的窗口与状态，新窗口不受影响。
    unsafe { DestroyWindow(one) };
    assert_eq!(user_data(one), 0);
    assert_eq!(user_data(two), Arc::as_ptr(&second) as isize);
    // 第二、第三条连接还能继续重建。
    unsafe { DestroyWindow(two) };
    let third = shared();
    let (three, icon_three, owned_three) = open(&third, None).expect("再次重建托盘窗口");
    assert_eq!(user_data(three), Arc::as_ptr(&third) as isize);
    unsafe { DestroyWindow(three) };
    for (icon, owned) in [
        (icon_one, owned_one),
        (icon_two, owned_two),
        (icon_three, owned_three),
    ] {
        if owned && !icon.is_null() {
            unsafe { DestroyIcon(icon) };
        }
    }
}
