//! 锁定页与口令设置对话框：口令输入始终掩码显示，错误只给通用提示。

use cpui::{Align, IconName, Shortcut, Ui};

use super::{Lock, MAX_PASSWORD_CHARS, SettingsDraft};

const DIALOG: &str = "ica-lock-settings";

/// 锁定或解锁改变了宿主需要同步的状态：既重绘当前窗，也唤醒 App::update。
fn wake(ui: &mut Ui<'_>) {
    ui.request_repaint();
    ui.waker().wake();
}

/// Ctrl+L：主窗、独立聊天窗、检索窗等任一窗口都响应；已设口令立即锁定，未设时先设置。
pub fn shortcut(ui: &mut Ui<'_>, lock: &mut Lock) {
    if lock.is_locked() {
        return;
    }
    if ui.shortcut_pressed(Shortcut::command('l')) {
        trigger(ui, lock);
    }
}

/// 账号菜单与快捷键共用的统一入口：有口令就锁定，否则在当前窗口打开口令设置。
pub fn trigger(ui: &mut Ui<'_>, lock: &mut Lock) {
    if lock.has_password() {
        lock.lock_now();
        wake(ui);
        return;
    }
    // 已经有设置框在某个仍打开的窗口里时不重复打开或顶掉草稿。
    if let Some(owner) = lock.settings_window
        && (owner == ui.window() || ui.is_window_open(owner))
    {
        return;
    }
    open_settings(ui, lock);
}

/// 打开设置（或修改）锁定口令的对话框，并记下它属于当前窗口。
pub fn open_settings(ui: &mut Ui<'_>, lock: &mut Lock) {
    lock.settings = Some(SettingsDraft::default());
    lock.settings_window = Some(ui.window());
    ui.open_dialog(DIALOG);
}

/// 锁定页覆盖整个窗口；锁定期间不绘制任何聊天或偏好内容。
pub fn screen(ui: &mut Ui<'_>, lock: &mut Lock) {
    if ui.is_dialog_open(DIALOG) {
        ui.close_dialog(DIALOG);
    }
    lock.settings = None;
    lock.settings_window = None;
    if lock.is_damaged() {
        damaged(ui, lock);
        return;
    }
    let t = ui.theme();
    let error = lock.unlock_error;
    let input = &mut lock.unlock_input;
    let mut submit = false;
    ui.column().fill().bg(t.background).center().children(|ui| {
        ui.column()
            .w(360)
            .rounded(16)
            .bg_surface()
            .shadow_md()
            .p(28)
            .gap(12)
            .children(|ui| {
                ui.row().w_fill().center().children(|ui| {
                    ui.icon(IconName::LockKeyhole).size(36).text_color(t.accent);
                });
                ui.text("Icalingua 已锁定")
                    .w_fill()
                    .text_size(20)
                    .font_semibold()
                    .text_align(Align::Center);
                ui.text("输入锁定口令后才能继续查看聊天。")
                    .w_fill()
                    .text_sm()
                    .muted()
                    .text_align(Align::Center);
                let response = ui
                    .text_input(input)
                    .password()
                    .placeholder("口令")
                    .aria_label("锁定口令")
                    .max_length(MAX_PASSWORD_CHARS)
                    .autofocus()
                    .response();
                if let Some(error) = error {
                    ui.text(error).text_color(t.danger).text_sm();
                }
                submit = response.submitted();
                if ui.button("解锁").primary().large().w_fill().clicked() {
                    submit = true;
                }
            });
    });
    if submit {
        let attempt = std::mem::take(&mut lock.unlock_input);
        if lock.unlock(&attempt) {
            ui.toast("已解锁").success();
            wake(ui);
        } else {
            ui.request_repaint();
        }
    }
}

/// 记录损坏或不可读时的恢复页：继续遮住全部内容，只提示修复或移除记录文件。
fn damaged(ui: &mut Ui<'_>, lock: &mut Lock) {
    let t = ui.theme();
    let path = lock
        .record_path()
        .map_or_default(|path| path.display().to_string());
    let error = lock.unlock_error;
    let mut retry = false;
    ui.column().fill().bg(t.background).center().children(|ui| {
        ui.column()
            .w(420)
            .rounded(16)
            .bg_surface()
            .shadow_md()
            .p(28)
            .gap(12)
            .children(|ui| {
                ui.row().w_fill().center().children(|ui| {
                    ui.icon(IconName::LockKeyhole).size(36).text_color(t.danger);
                });
                ui.text("Icalingua 已锁定")
                    .w_fill()
                    .text_size(20)
                    .font_semibold()
                    .text_align(Align::Center);
                ui.text("锁定口令记录无法读取或已损坏。为保护隐私，已阻止进入聊天界面。")
                    .text_sm()
                    .muted();
                ui.text("请修复或删除下面的本机记录文件，然后点「重试读取」：")
                    .text_sm()
                    .muted();
                if !path.is_empty() {
                    ui.text(&path).text_sm().truncate().tooltip(&path);
                }
                if let Some(error) = error {
                    ui.text(error).text_color(t.danger).text_sm();
                }
                retry = ui.button("重试读取").primary().large().w_fill().clicked();
            });
    });
    if retry {
        if lock.retry_record() {
            if lock.is_locked() {
                ui.toast("已读取锁定记录，请输入口令").success();
            } else {
                ui.toast("已清除锁定记录").success();
            }
            wake(ui);
        } else {
            ui.request_repaint();
        }
    }
}

/// 设置、修改或移除锁定口令的模态对话框。
pub fn settings(ui: &mut Ui<'_>, lock: &mut Lock) {
    if lock.settings_window != Some(ui.window()) {
        return;
    }
    let existing = lock.verifier.is_some();
    let Some(draft) = lock.settings.as_mut() else {
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        lock.settings_window = None;
        return;
    };
    let mut submit = false;
    let mut remove = false;
    let mut cancel = false;
    ui.dialog(DIALOG).title("锁定口令").children(|ui| {
        ui.column().w(360).gap(10).children(|ui| {
            let t = ui.theme();
            ui.text(if existing {
                "锁定后需输入口令才能查看聊天。可在这里修改，或验证当前口令后移除。"
            } else {
                "设置后，启动应用或按 Ctrl+L 时需先输入口令才能查看聊天。"
            })
            .text_sm()
            .muted();
            if existing {
                ui.text("当前口令").text_sm();
                ui.text_input(&mut draft.current)
                    .password()
                    .placeholder("当前口令")
                    .aria_label("当前口令")
                    .max_length(MAX_PASSWORD_CHARS)
                    .autofocus()
                    .response();
            }
            ui.text("新口令").text_sm();
            let next = ui
                .text_input(&mut draft.next)
                .password()
                .placeholder("新口令")
                .aria_label("新口令")
                .max_length(MAX_PASSWORD_CHARS);
            let next = if existing { next } else { next.autofocus() };
            next.response();
            ui.text("确认新口令").text_sm();
            ui.text_input(&mut draft.confirm)
                .password()
                .placeholder("确认新口令")
                .aria_label("确认新口令")
                .max_length(MAX_PASSWORD_CHARS)
                .response();
            if let Some(error) = draft.error {
                ui.text(error).text_color(t.danger).text_sm();
            }
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                if existing && ui.button("移除口令").ghost().clicked() {
                    remove = true;
                }
                ui.spacer();
                if ui.button("取消").ghost().clicked() {
                    cancel = true;
                }
                if ui.button("保存口令").primary().clicked() {
                    submit = true;
                }
            });
        });
    });
    if ui.dialog_dismissed(DIALOG) || cancel {
        lock.settings = None;
        lock.settings_window = None;
        if ui.is_dialog_open(DIALOG) {
            ui.close_dialog(DIALOG);
        }
        return;
    }
    if !(submit || remove) {
        return;
    }
    let Some(draft) = lock.settings.take() else {
        return;
    };
    match apply(lock, existing, &draft, remove) {
        Ok(message) => {
            lock.settings_window = None;
            ui.close_dialog(DIALOG);
            ui.toast(message).success();
        }
        Err(error) => {
            let mut draft = draft;
            draft.error = Some(error);
            if error == "当前口令不正确" {
                draft.current.clear();
            }
            lock.settings = Some(draft);
            ui.request_repaint();
        }
    }
}

fn apply(
    lock: &mut Lock,
    existing: bool,
    draft: &SettingsDraft,
    remove: bool,
) -> Result<&'static str, &'static str> {
    if existing {
        if draft.current.is_empty() || !lock.verify(&draft.current) {
            return Err("当前口令不正确");
        }
        if remove {
            lock.remove_password()?;
            return Ok("已移除锁定口令");
        }
        if draft.next.is_empty() {
            return Err("请输入新口令");
        }
        if draft.next != draft.confirm {
            return Err("两次输入的新口令不一致");
        }
        lock.set_password(&draft.next)?;
        Ok("已更新锁定口令")
    } else {
        if draft.next.is_empty() {
            return Err("请输入新口令");
        }
        if draft.next != draft.confirm {
            return Err("两次输入的新口令不一致");
        }
        lock.set_password(&draft.next)?;
        Ok("已设置锁定口令")
    }
}
