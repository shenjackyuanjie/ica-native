//! 启动页的配置文件编辑器：只编辑当前选中的 TOML，保存前校验配置。

mod persistence;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::PathBuf;

use cpui::Ui;
pub use persistence::{replace_with_backup, save_to};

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
