//! 启动页的旧版配置迁移确认与写入。

use std::path::PathBuf;

use cpui::{IconName, Ui};
use ica_config::IcaCfg;

use crate::bridge::config;
use crate::preferences::config_editor::replace_with_backup;

const DIALOG: &str = "legacy-config-migration";

pub struct Migration {
    pub path: PathBuf,
    backup: PathBuf,
    source: String,
    converted: String,
    error: Option<&'static str>,
}

impl Migration {
    pub fn new(path: PathBuf, source: String, cfg: &IcaCfg) -> Result<Self, &'static str> {
        // 校验失败保留具体且已脱敏的原因；不能用迁移绕过现有连接检查。
        config::validate_cfg(cfg)?;
        let converted = toml::to_string_pretty(cfg).map_err(|_| "无法生成新版 Bridge 配置")?;
        let mut backup = path.as_os_str().to_os_string();
        backup.push(".bak");
        Ok(Self {
            path,
            backup: backup.into(),
            source,
            converted,
            error: None,
        })
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) -> Option<PathBuf> {
        let mut confirm = false;
        let mut cancel = false;
        let width = (ui.window_size().0 - 72.0).clamp(240.0, 480.0);
        ui.dialog(DIALOG).title("迁移旧版配置").children(|ui| {
            ui.column().w(width).gap(8).children(|ui| {
                ui.text("保留 Bridge 账号、主窗设置及可转换的偏好。已停用的旧设置和全局 Noticer 凭证仅保留在备份中。").text_sm();
                ui.text("新版配置将写回：").text_sm().font_medium();
                ui.text(self.path.display().to_string()).text_sm().selectable();
                ui.text("旧文件原样备份到：").text_sm().font_medium();
                ui.text(self.backup.display().to_string()).text_sm().selectable();
                ui.text("迁移不会自动连接 Bridge；备份含私钥，请妥善保管。").text_sm().muted();
                if let Some(error) = self.error {
                    let danger = ui.theme().danger;
                    ui.text(error).text_sm().text_color(danger);
                }
                ui.row().gap(8).children(|ui| {
                    confirm = ui.button("备份并迁移").primary().clicked();
                    cancel = ui.button("取消").ghost().clicked();
                });
            });
        });
        if cancel || !ui.is_dialog_open(DIALOG) {
            self.error = None;
            ui.close_dialog(DIALOG);
        } else if confirm {
            match replace_with_backup(&self.path, &self.source, &self.converted, &self.backup) {
                Ok(()) => {
                    ui.close_dialog(DIALOG);
                    return Some(self.backup.clone());
                }
                Err(error) => self.error = Some(error),
            }
        }
        None
    }
}

pub fn entry(ui: &mut Ui<'_>) {
    ui.text("检测到 0.1 旧版配置").font_semibold();
    ui.text("升级配置格式后才能连接。原文件会保留为同目录的 .bak 备份。")
        .text_sm()
        .muted();
    if ui
        .button("迁移旧版配置")
        .icon(IconName::ArrowRight)
        .large()
        .w_fill()
        .primary()
        .clicked()
    {
        ui.open_dialog(DIALOG);
    }
}
