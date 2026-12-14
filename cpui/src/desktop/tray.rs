//! Windows 系统托盘：Shell_NotifyIcon 图标、左键恢复主窗口、右键菜单打开或退出。

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::desktop::Snapshot;
use cpui::{Bitmap, Waker};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    HICON, HMENU, ICONINFO, IDI_APPLICATION, LoadIconW, MENU_ITEM_FLAGS, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SM_CXSMICON, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

const WM_TRAY: u32 = WM_APP + 1;
const WM_REFRESH: u32 = WM_APP + 2;
const WM_TIP: u32 = WM_APP + 3;
const ID_OPEN: usize = 1;
const ID_QUIT: usize = 2;
/// 未读条目的命令号从这里开始，按菜单里的顺序递增。
const ID_ROOM: usize = 100;
const TIP: &str = "Icalingua";

/// 等建窗和加图标的时限；超时按注册失败处理，线程自己收尾。
const READY: Duration = Duration::from_secs(1);

/// 托盘菜单文案；换语言时整体替换，托盘线程只读。
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Labels {
    pub open: &'static str,
    pub quit: &'static str,
    /// 未读会话区标题。
    pub unread: &'static str,
    /// 没有未读时的说明。
    pub empty: &'static str,
    /// 溢出计数后缀，例如「个未读会话」。
    pub more: &'static str,
}

/// 一个进程只有一个托盘，窗口过程靠它找回状态。
static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

struct Shared {
    hwnd: AtomicIsize,
    icon: AtomicBool,
    want: AtomicBool,
    reopen: AtomicBool,
    quit: AtomicBool,
    hicon: AtomicIsize,
    taskbar: AtomicU32,
    /// 提示里要显示的未读数；`None` 用品牌名，不带任何人名或消息内容。
    tip: Mutex<Option<u32>>,
    /// 主线程算好的未读快照；右键时照它现拼菜单。
    unread: Mutex<Snapshot>,
    /// 点中的会话界面键，等主线程取走。
    pick: Mutex<Option<i64>>,
    labels: Mutex<Labels>,
    waker: Waker,
}

/// 托盘入口。`start` 返回 `None` 表示注册失败，调用方按“关闭即退出”处理。
pub struct Tray {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    finished: mpsc::Receiver<()>,
}

impl Tray {
    pub fn start(waker: Waker, labels: Labels, icon: Option<Bitmap>) -> Option<Tray> {
        let shared = Arc::new(Shared {
            hwnd: AtomicIsize::new(0),
            icon: AtomicBool::new(false),
            want: AtomicBool::new(true),
            reopen: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            hicon: AtomicIsize::new(0),
            taskbar: AtomicU32::new(0),
            tip: Mutex::new(None),
            unread: Mutex::new(Snapshot::default()),
            pick: Mutex::new(None),
            labels: Mutex::new(labels),
            waker,
        });
        let state = Arc::clone(&shared);
        if SHARED.set(state).is_err() {
            return None;
        }
        let (ready, attempt) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let state = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("tray".into())
            .spawn(move || run(&state, icon, ready, finished))
            .ok()?;
        // 超时就让接收端掉线，线程发现没人等它时会删掉图标退出。
        match attempt.recv_timeout(READY) {
            Ok(true) => Some(Tray {
                shared,
                thread: Some(thread),
                finished: done,
            }),
            _ => None,
        }
    }

    /// 图标此刻是否真在托盘里；不在就没有后台入口。
    pub fn icon_visible(&self) -> bool {
        self.shared.icon.load(Ordering::Relaxed)
    }

    pub fn set_labels(&self, labels: Labels) {
        let mut current = self
            .shared
            .labels
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if *current != labels {
            *current = labels;
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        if self.shared.want.swap(enabled, Ordering::Relaxed) != enabled {
            self.post(WM_REFRESH);
        }
    }

    /// 托盘提示里的未读数字；`None` 恢复品牌名。只在数字变化时通知托盘线程，
    /// 主窗口隐藏时也照常生效。
    pub fn set_tip(&self, unread: Option<u32>) {
        let changed = {
            let mut tip = self
                .shared
                .tip
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let changed = *tip != unread;
            *tip = unread;
            changed
        };
        if changed {
            self.post(WM_TIP);
        }
    }

    /// 菜单用的未读快照；只有真的变了才换，省掉每帧复制会话名。
    pub fn set_unread(&self, snapshot: &Snapshot) {
        let mut current = self
            .shared
            .unread
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if *current != *snapshot {
            current.clone_from(snapshot);
        }
    }

    /// 托盘里点中的会话界面键；主线程取走后接管。
    pub fn take_room(&self) -> Option<i64> {
        self.shared
            .pick
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    pub fn take_reopen(&self) -> bool {
        self.shared.reopen.swap(false, Ordering::Relaxed)
    }

    pub fn take_quit(&self) -> bool {
        self.shared.quit.swap(false, Ordering::Relaxed)
    }

    fn post(&self, message: u32) {
        let hwnd = self.shared.hwnd.load(Ordering::Relaxed) as HWND;
        if !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, message, 0, 0) };
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.post(WM_CLOSE);
        let stopped = !matches!(
            self.finished.recv_timeout(Duration::from_millis(500)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        if stopped && let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 建窗口、加图标并跑消息循环；`ready` 报告图标是否进了托盘。
fn run(
    shared: &Arc<Shared>,
    icon: Option<Bitmap>,
    ready: mpsc::Sender<bool>,
    finished: mpsc::Sender<()>,
) {
    let Some((hwnd, hicon, owned)) = open(shared, icon) else {
        let _ = ready.send(false);
        return;
    };
    let added = unsafe { send_icon(hwnd, hicon, &tip_text(shared), NIM_ADD) };
    shared.icon.store(added, Ordering::Relaxed);
    // 注册失败或调用方已经放弃：不进消息循环，收窗口时删掉图标。
    let waiting = ready.send(added).is_ok();
    if added && waiting {
        let mut message = MSG::default();
        while unsafe { GetMessageW(&raw mut message, std::ptr::null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
    }
    unsafe { DestroyWindow(hwnd) };
    if owned && !hicon.is_null() {
        unsafe { DestroyIcon(hicon) };
    }
    let _ = finished.send(());
}

/// 建不可见窗口，准备好图标；应用图标自己做，系统缺省图标不归我们释放。
fn open(shared: &Arc<Shared>, icon: Option<Bitmap>) -> Option<(HWND, HICON, bool)> {
    let name = wide("IcalinguaTray");
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: name.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&raw const class) == 0 {
            return None;
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            name.as_ptr(),
            name.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return None;
        }
        shared.hwnd.store(hwnd as isize, Ordering::Relaxed);
        shared.taskbar.store(
            RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            Ordering::Relaxed,
        );
        let (hicon, owned) = match icon.as_ref().and_then(icon_handle) {
            Some(hicon) => (hicon, true),
            None => (LoadIconW(std::ptr::null_mut(), IDI_APPLICATION), false),
        };
        shared.hicon.store(hicon as isize, Ordering::Relaxed);
        Some((hwnd, hicon, owned))
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(shared) = SHARED.get() {
        if message == WM_TRAY {
            unsafe { tray_event(shared, hwnd, lparam) };
            return 0;
        }
        if message == WM_REFRESH {
            unsafe { refresh(shared, hwnd, false) };
            return 0;
        }
        if message == WM_TIP {
            unsafe { retip(shared) };
            return 0;
        }
        // Explorer 重启后旧图标没了：这里不认 icon 状态，直接重加。
        let taskbar = shared.taskbar.load(Ordering::Relaxed);
        if taskbar != 0 && message == taskbar {
            unsafe { refresh(shared, hwnd, true) };
            return 0;
        }
        if message == WM_DESTROY {
            destroy(shared, hwnd);
            return 0;
        }
    }
    if message == WM_CLOSE {
        unsafe { DestroyWindow(hwnd) };
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// 收掉入口：删图标、清句柄，并唤醒应用让它把主窗口显示回来。
fn destroy(shared: &Shared, hwnd: HWND) {
    if shared.icon.swap(false, Ordering::Relaxed) {
        unsafe { send_icon(hwnd, std::ptr::null_mut(), "", NIM_DELETE) };
    }
    shared.hwnd.store(0, Ordering::Relaxed);
    shared.hicon.store(0, Ordering::Relaxed);
    unsafe { PostQuitMessage(0) };
    shared.waker.wake();
}

unsafe fn tray_event(shared: &Shared, hwnd: HWND, lparam: LPARAM) {
    match (lparam as u32) & 0xFFFF {
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => act(shared, Act::Reopen),
        WM_RBUTTONUP => unsafe { menu(shared, hwnd) },
        _ => {}
    }
}

/// 右键菜单：未读会话直达、打开主窗口或退出。
/// 菜单每次右键照快照现拼，托盘线程只读 `Snapshot`，不碰 `Chat`。
unsafe fn menu(shared: &Shared, hwnd: HWND) {
    unsafe {
        let handle = CreatePopupMenu();
        if handle.is_null() {
            return;
        }
        let labels = *shared
            .labels
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let unread = shared
            .unread
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if unread.rooms.is_empty() {
            append(handle, 0, MF_STRING | MF_GRAYED, labels.empty);
        } else {
            append(
                handle,
                0,
                MF_STRING | MF_GRAYED,
                &format!("{} · {}", labels.unread, unread.total),
            );
            for (index, room) in unread.rooms.iter().enumerate() {
                let text = format!("{} ({})", shorten(&room.name), room.unread);
                append(handle, ID_ROOM + index, MF_STRING, &text);
            }
            if unread.more > 0 {
                append(
                    handle,
                    0,
                    MF_STRING | MF_GRAYED,
                    &format!("{} {}", unread.more, labels.more),
                );
            }
        }
        AppendMenuW(handle, MF_SEPARATOR, 0, std::ptr::null());
        append(handle, ID_OPEN, MF_STRING, labels.open);
        append(handle, ID_QUIT, MF_STRING, labels.quit);
        let mut point = POINT::default();
        GetCursorPos(&raw mut point);
        SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            handle,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        ) as usize;
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(handle);
        if chosen == ID_OPEN {
            act(shared, Act::Reopen);
        } else if chosen == ID_QUIT {
            act(shared, Act::Quit);
        } else if let Some(room) = chosen
            .checked_sub(ID_ROOM)
            .and_then(|index| unread.rooms.get(index))
        {
            // 只回传界面键，下标和选中留给主线程。
            *shared
                .pick
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(room.id);
            shared.waker.wake();
        }
    }
}

/// 追加一条菜单项；`command` 为 0 时只是不可点的说明行。
unsafe fn append(handle: HMENU, command: usize, flags: MENU_ITEM_FLAGS, text: &str) {
    let text = wide(text);
    unsafe { AppendMenuW(handle, flags, command, text.as_ptr()) };
}

/// 长会话名截断，免得菜单被撑到半屏。
fn shorten(name: &str) -> String {
    const LIMIT: usize = 24;
    if name.chars().count() <= LIMIT {
        return name.to_owned();
    }
    name.chars()
        .take(LIMIT)
        .chain(std::iter::once('…'))
        .collect()
}

/// 按当前想要的状态增删图标；`force` 用于 Explorer 重启后无条件重加。
unsafe fn refresh(shared: &Shared, hwnd: HWND, force: bool) {
    let want = shared.want.load(Ordering::Relaxed);
    let current = shared.icon.load(Ordering::Relaxed);
    if !force && want == current {
        return;
    }
    let hicon = shared.hicon.load(Ordering::Relaxed) as HICON;
    // Explorer 重启后图标重建，提示文字在这里一并带上当前未读数。
    let tip = tip_text(shared);
    let added = want && unsafe { send_icon(hwnd, hicon, &tip, NIM_ADD) };
    if !added && current {
        unsafe { send_icon(hwnd, std::ptr::null_mut(), "", NIM_DELETE) };
    }
    shared.icon.store(added, Ordering::Relaxed);
    if want && !added {
        // 图标没上去就没有入口：立刻唤醒应用，隐藏时它会把自己显示回来。
        shared.waker.wake();
    }
}

/// 只换提示文字，图标和菜单不动；图标不在托盘里就等下次加图标时带上。
unsafe fn retip(shared: &Shared) {
    let hwnd = shared.hwnd.load(Ordering::Relaxed) as HWND;
    if hwnd.is_null() || !shared.icon.load(Ordering::Relaxed) {
        return;
    }
    let hicon = shared.hicon.load(Ordering::Relaxed) as HICON;
    let tip = tip_text(shared);
    unsafe { send_icon(hwnd, hicon, &tip, NIM_MODIFY) };
}

/// 提示文字：有未读时只给数字，不带联系人名或消息内容。
fn tip_text(shared: &Shared) -> String {
    let unread = *shared
        .tip
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    match unread {
        Some(count) => count.to_string(),
        None => TIP.to_string(),
    }
}

enum Act {
    Reopen,
    Quit,
}

fn act(shared: &Shared, act: Act) {
    match act {
        Act::Reopen => shared.reopen.store(true, Ordering::Relaxed),
        Act::Quit => shared.quit.store(true, Ordering::Relaxed),
    }
    shared.waker.wake();
}

unsafe fn send_icon(hwnd: HWND, hicon: HICON, tip: &str, message: u32) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: hicon,
        ..Default::default()
    };
    let tip = wide(tip);
    let length = tip.len().min(data.szTip.len());
    data.szTip[..length].copy_from_slice(&tip[..length]);
    unsafe { Shell_NotifyIconW(message, &raw const data) != 0 }
}

/// 把应用图标缩成系统小图标尺寸，做成 HICON。
fn icon_handle(bitmap: &Bitmap) -> Option<HICON> {
    let (width, height) = bitmap.size();
    let source = image::RgbaImage::from_raw(width, height, bitmap.rgba().to_vec())?;
    let size = unsafe { GetSystemMetrics(SM_CXSMICON).clamp(16, 64) } as u32;
    let scaled =
        image::imageops::resize(&source, size, size, image::imageops::FilterType::Triangle);
    unsafe { create_icon(size, scaled.as_raw()) }
}

unsafe fn create_icon(size: u32, rgba: &[u8]) -> Option<HICON> {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: size as i32,
        // 负高度表示自上而下，和 RGBA 的行序一致。
        biHeight: -(size as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..Default::default()
    };
    let info = BITMAPINFO {
        bmiHeader: header,
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let color = unsafe {
        CreateDIBSection(
            std::ptr::null_mut(),
            &raw const info,
            DIB_RGB_COLORS,
            &raw mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if color.is_null() || bits.is_null() {
        return None;
    }
    let pixels = bits.cast::<u8>();
    for (index, pixel) in rgba.as_chunks::<4>().0.iter().enumerate() {
        unsafe {
            *pixels.add(index * 4) = pixel[2];
            *pixels.add(index * 4 + 1) = pixel[1];
            *pixels.add(index * 4 + 2) = pixel[0];
            *pixels.add(index * 4 + 3) = pixel[3];
        }
    }
    let mask = unsafe { CreateBitmap(size as i32, size as i32, 1, 1, std::ptr::null()) };
    let icon = unsafe {
        CreateIconIndirect(&ICONINFO {
            fIcon: 1,
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        })
    };
    unsafe {
        DeleteObject(color);
        if !mask.is_null() {
            DeleteObject(mask);
        }
    }
    (!icon.is_null()).then_some(icon)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
