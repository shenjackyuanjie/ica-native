//! 原图保存的目录选择；Windows 原生窗口用现代 Shell 对话框。

#[cfg(windows)]
mod windows;

use std::path::PathBuf;

#[cfg(windows)]
use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use cpui::{FileDialog, FileDialogOutcome, Ui};
#[cfg(windows)]
use tokio::sync::oneshot::{Receiver, error::TryRecvError};

pub enum Outcome {
    Chosen(PathBuf),
    Cancelled,
    Unavailable,
}

pub enum Picker {
    Cpui((&'static str, u64)),
    #[cfg(windows)]
    Native(Receiver<Outcome>),
}

impl Picker {
    pub fn open(ui: &mut Ui<'_>, key: (&'static str, u64), title: &'static str) -> Self {
        #[cfg(windows)]
        if let Ok(handle) = ui.window_handle()
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            let hwnd = handle.hwnd.get();
            ui.request_repaint();
            return Self::Native(windows::open(hwnd, title, ui.waker()));
        }
        // 非 Windows 以及没有原生窗口的离屏测试均走 CPUI 的结果通道。
        ui.show_file_dialog(key, FileDialog::open_folder().title(title));
        Self::Cpui(key)
    }

    pub fn outcome(&mut self, ui: &Ui<'_>) -> Option<Outcome> {
        match self {
            Self::Cpui(key) => match ui.file_dialog_outcome(*key)? {
                FileDialogOutcome::Chosen(paths) => paths.first().cloned().map(Outcome::Chosen),
                FileDialogOutcome::Cancelled => Some(Outcome::Cancelled),
                FileDialogOutcome::Unavailable => Some(Outcome::Unavailable),
                _ => None,
            },
            #[cfg(windows)]
            Self::Native(result) => match result.try_recv() {
                Ok(outcome) => Some(outcome),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Closed) => Some(Outcome::Unavailable),
            },
        }
    }
}
