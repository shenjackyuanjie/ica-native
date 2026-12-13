//! 只调整本次运行的界面，不读取或写回账号配置。

#[cfg(test)]
#[path = "preferences/tests/preferences.rs"]
mod tests;

use cpui::{IconName, Shortcut, Ui};

use crate::{model::Chat, shell};

const DIALOG: &str = "preferences";

#[derive(Default)]
pub struct Preferences {
    pub hide_previews: bool,
    reduce_motion: bool,
}

pub fn button(ui: &mut Ui<'_>) {
    if ui
        .button("偏好设置")
        .ghost()
        .icon(IconName::Settings)
        .icon_only()
        .tooltip("偏好设置 · Ctrl+,")
        .clicked()
    {
        ui.open_dialog(DIALOG);
    }
}

/// 放在侧栏之外。缩放使主窗跨过窄屏断点时，弹窗仍可操作。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    if ui.shortcut_pressed(Shortcut::command(',')) {
        ui.open_dialog(DIALOG);
    }
    let prefs = &mut chat.preferences;
    ui.dialog(DIALOG).title("偏好设置").children(|ui| {
        ui.column().w_fill().gap(16).children(|ui| {
            ui.column().w_fill().gap(6).children(|ui| {
                ui.text("界面缩放").font_medium();
                let mut zoom = (ui.zoom() * 100.0).round() as i32;
                if ui
                    .segmented(&mut zoom)
                    .w_fill()
                    .aria_label("界面缩放")
                    .children(|group| {
                        group.item(90, "90%");
                        group.item(100, "100%");
                        group.item(110, "110%");
                    })
                {
                    ui.set_zoom(zoom as f32 / 100.0);
                }
            });
            if ui
                .switch(&mut prefs.reduce_motion, "减少界面动效")
                .changed()
            {
                let theme = |dark| {
                    let mut theme = shell::theme(dark);
                    if prefs.reduce_motion {
                        theme.motion = 0.0;
                    }
                    theme
                };
                ui.set_themes(theme(false), theme(true));
            }
            let mut rail = !chat.groups.hide_chat_group_sidebar && !chat.groups.disable_chat_group;
            if ui.switch(&mut rail, "显示聊天分组栏").changed() {
                chat.groups.disable_chat_group = false;
                chat.groups.hide_chat_group_sidebar = !rail;
            }
            let mut badges = !chat.groups.disable_chat_group_dot;
            if ui.switch(&mut badges, "显示分组未读徽标").changed() {
                chat.groups.disable_chat_group_dot = !badges;
            }
            ui.column().w_fill().gap(5).children(|ui| {
                ui.switch(&mut prefs.hide_previews, "隐藏会话预览");
                ui.text("会话列表不显示消息和草稿正文。").muted().text_sm();
            });
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text("仅本次运行生效").muted().text_sm();
                ui.spacer();
                if ui.button("完成").primary().clicked() {
                    ui.close_dialog(DIALOG);
                }
            });
        });
    });
}
