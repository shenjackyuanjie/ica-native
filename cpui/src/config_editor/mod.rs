//! 启动页的配置文件编辑器：只编辑当前选中的 TOML，保存前校验语法。

#[cfg(test)]
mod tests;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use cpui::Ui;

const DIALOG: &str = "config-editor";

#[derive(Default)]
pub struct ConfigEditor {
    path: Option<PathBuf>,
    text: String,
    open: bool,
    opening: bool,
    readable: bool,
    read_error: Option<String>,
    error: Option<String>,
    notice: Option<String>,
}

impl ConfigEditor {
    /// 读取当前选中的配置文件；不会扫描或切换其他路径。
    pub fn open(&mut self, path: PathBuf) {
        self.path = Some(path.clone());
        self.open = true;
        self.opening = true;
        self.readable = false;
        self.read_error = None;
        self.error = None;
        self.notice = None;
        match fs::read_to_string(&path) {
            Ok(text) => {
                self.text = text;
                self.readable = true;
            }
            Err(error) => {
                self.text.clear();
                self.read_error = Some(format!("读取配置失败，当前文件不可编辑：{error}"));
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) {
        if std::mem::take(&mut self.opening) {
            ui.open_dialog(DIALOG);
        }
        if !self.open {
            if ui.is_dialog_open(DIALOG) {
                ui.close_dialog(DIALOG);
            }
            return;
        }
        let height = (ui.window_size().1 - 210.0).clamp(300.0, 620.0);
        let mut save = false;
        let mut close = false;
        ui.dialog(DIALOG).title("编辑配置文件").children(|ui| {
            ui.column().w(680).h(height).gap(8).children(|ui| {
                if let Some(path) = &self.path {
                    ui.text(path.display().to_string())
                        .truncate()
                        .w_fill()
                        .text_sm()
                        .muted();
                }
                let text_height = (height - 92.0).max(160.0);
                if self.readable {
                    ui.textarea(&mut self.text)
                        .aria_label("配置文件内容")
                        .w_fill()
                        .h(text_height);
                } else {
                    let danger = ui.theme().danger;
                    ui.text(self.read_error.as_deref().unwrap_or("当前文件不可编辑"))
                        .text_color(danger)
                        .text_sm();
                }
                if let Some(error) = &self.error {
                    let danger = ui.theme().danger;
                    ui.text(error).text_color(danger).text_sm();
                }
                if let Some(notice) = &self.notice {
                    ui.text(notice).text_sm();
                }
                ui.row().w_fill().gap(8).children(|ui| {
                    if ui
                        .button("保存")
                        .primary()
                        .disabled(!self.readable)
                        .clicked()
                    {
                        save = true;
                    }
                    if ui.button("关闭").ghost().clicked() {
                        close = true;
                    }
                });
            });
        });
        if save {
            self.save();
        }
        if close || !ui.is_dialog_open(DIALOG) {
            self.open = false;
            self.opening = false;
            ui.close_dialog(DIALOG);
        }
    }

    fn save(&mut self) {
        if !self.readable {
            self.error = Some("当前配置文件读取失败，不能保存".into());
            self.notice = None;
            return;
        }
        let Some(path) = self.path.as_deref() else {
            self.error = Some("没有选中的配置文件".into());
            self.notice = None;
            return;
        };
        match save_to(path, &self.text) {
            Ok(()) => {
                self.error = None;
                self.notice = Some("已保存。需要重新连接后才会生效。".into());
            }
            Err(error) => {
                self.error = Some(error);
                self.notice = None;
            }
        }
    }
}

/// 写同目录临时文件并校验 TOML，通过后原子替换原路径；任何失败都不修改原文件。
pub fn save_to(path: &Path, text: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temp = temp_path(path, parent);
    let result = stage_and_replace(path, &temp, text);
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 写同目录临时文件，校验临时文件内容，再原子替换目标。
fn stage_and_replace(path: &Path, temp: &Path, text: &str) -> Result<(), String> {
    stage_text(temp, text)?;
    replace_file(temp, path).map_err(|error| format!("替换配置文件失败：{error}"))
}

/// 只写临时文件并按完整 `IcaCfg` 校验 schema、私钥与端点；目标文件此时仍保持原样。
fn stage_text(temp: &Path, text: &str) -> Result<(), String> {
    fs::write(temp, text).map_err(|error| format!("写入临时文件失败：{error}"))?;
    let staged = fs::read_to_string(temp).map_err(|error| format!("读取临时文件失败：{error}"))?;
    let config: ica_config::IcaCfg =
        toml::from_str(&staged).map_err(|error| format!("配置格式错误：{error}"))?;
    crate::bridge::config::validate_cfg(&config).map_err(str::to_owned)
}

fn temp_path(path: &Path, parent: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(|| "config".into(), |name| name.to_string_lossy());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    parent.join(format!(".{name}.tmp-{}-{stamp}", std::process::id()))
}

#[cfg(windows)]
fn replace_file(temp: &Path, path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let from: Vec<u16> = temp.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // MoveFileExW 在同一目录内原地替换；失败时目标文件保持原样。
    let result = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(temp: &Path, path: &Path) -> io::Result<()> {
    fs::rename(temp, path)
}
