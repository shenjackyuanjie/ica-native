//! Windows 原图保存目录选择器。
//!
//! 系统文件夹对话框必须运行在独立 STA 线程；本模块负责 COM 生命周期、隐藏 owner 窗口
//! 和重复打开保护，业务线程只接收 [`Outcome`]。

use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

use cpui::Waker;
use tokio::sync::oneshot::{self, Receiver};
use windows::{
    Win32::{
        Foundation::{ERROR_BUSY, ERROR_CANCELLED, HANDLE, HWND, RECT},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
        UI::{
            Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled},
            Shell::{
                FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
                FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, GetPropW, GetWindowRect, RemovePropW,
                SetForegroundWindow, SetPropW, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
    core::{PCWSTR, Result, w},
};

use super::Outcome;

static OPEN: AtomicBool = AtomicBool::new(false);
const OWNER_PROP: PCWSTR = w!("IcaNativeOriginalSaveFolderOwner");

struct OpenGuard;

impl Drop for OpenGuard {
    fn drop(&mut self) {
        OPEN.store(false, Ordering::Relaxed);
    }
}

/// 异步打开系统目录选择器；同一时间已有选择器时返回 `Unavailable`。
pub fn open(hwnd: isize, title: &'static str, wake: Waker) -> Receiver<Outcome> {
    let (send, result) = oneshot::channel();
    // 业务来源失效时会丢弃接收端；仍打开的系统对话框不能与下一次选择重叠。
    if OPEN.swap(true, Ordering::Relaxed) {
        let _ = send.send(Outcome::Unavailable);
        return result;
    }
    let guard = OpenGuard;
    if let Err(error) = std::thread::Builder::new()
        .name("ica-original-folder".into())
        .spawn(move || {
            if send.is_closed() {
                return;
            }
            let outcome = match select(HWND(hwnd as _), title) {
                Ok(path) => Outcome::Chosen(path),
                Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => Outcome::Cancelled,
                Err(error) => {
                    tracing::warn!(code = ?error.code(), "无法选择原图保存目录");
                    Outcome::Unavailable
                }
            };
            drop(guard);
            if send.send(outcome).is_ok() {
                wake.wake();
            }
        })
    {
        tracing::warn!(%error, "无法启动原图目录选择线程");
    }
    result
}

fn select(main: HWND, title: &str) -> Result<PathBuf> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: 此线程成功初始化了 COM，对话框和 Shell 对象均已释放。
            unsafe { CoUninitialize() };
        }
    }

    // SAFETY: 这是只供本次选择使用的线程，所有 COM 调用与释放均留在其 STA 中。
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()? };
    let _apartment = Apartment;
    let owner = DialogOwner::new(main)?;
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // SAFETY: owner 和标题在调用期间有效；Shell 返回的路径用 COM 分配器释放。
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()?;
        dialog.SetOptions(
            options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
        )?;
        dialog.SetTitle(PCWSTR(title.as_ptr()))?;
        dialog.Show(Some(owner.window))?;
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let directory = PathBuf::from(OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Ok(directory)
    }
}

/// 和 CPUI 一样，用对话框线程创建的隐藏 owner，避免 UI 和对话框的输入队列绑定。
struct DialogOwner {
    main: HWND,
    window: HWND,
}

impl DialogOwner {
    fn new(main: HWND) -> Result<Self> {
        let mut rect = RECT::default();
        // SAFETY: 窗口 API 可跨线程调用，rect 是本地可写内存；隐藏窗口只在本线程使用。
        unsafe {
            GetWindowRect(main, &raw mut rect)?;
            if !IsWindowEnabled(main).as_bool() {
                return Err(ERROR_BUSY.into());
            }
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                PCWSTR::null(),
                WS_POPUP,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                None,
                None,
                None,
                None,
            )?;
            let owner = Self { main, window };
            SetPropW(main, OWNER_PROP, Some(HANDLE(window.0)))?;
            let _ = EnableWindow(main, false);
            Ok(owner)
        }
    }
}

impl Drop for DialogOwner {
    fn drop(&mut self) {
        // SAFETY: 只恢复仍带有本次标记的发起窗口；隐藏窗口在创建它的线程上销毁。
        unsafe {
            if GetPropW(self.main, OWNER_PROP).0 == self.window.0 {
                let _ = RemovePropW(self.main, OWNER_PROP);
                let _ = EnableWindow(self.main, true);
                let _ = SetForegroundWindow(self.main);
            }
            let _ = DestroyWindow(self.window);
        }
    }
}
