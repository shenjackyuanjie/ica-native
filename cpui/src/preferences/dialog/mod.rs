//! 偏好设置的模态与独立窗口：页面切换、草稿提交和实时外观预览。

mod about;
mod chat;
mod display;
mod general;
#[cfg(test)]
mod tests;

use crate::preferences::{Chat, DIALOG, Density, DisplayUi, Font, FontUi, Settings, SettingsExt};
use cpui::{Key, Options, Shortcut, Ui, Window};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    General,
    Display,
    Chat,
    About,
}

/// 偏好在独立窗口里的身份：同名窗口反复打开只会聚焦已开的那份。
pub fn window() -> Window {
    Window::named(DIALOG)
}

fn options(ui: &Ui<'_>) -> Options {
    let tr = crate::app::i18n::text(ui);
    crate::app::windows::options(tr.preferences_title)
        .size(520, 720)
        .min_size(380, 480)
        .locale(ui.locale())
}

/// 独立窗口已开时只聚焦它，否则在主窗打开模态，避免同时出现两份草稿。
pub fn open(ui: &mut Ui<'_>) {
    if ui.is_window_open(window()) {
        ui.open_window(window(), options(ui));
    } else {
        ui.open_dialog(DIALOG);
    }
}

#[derive(Default)]
pub struct Editor {
    page: Page,
    pub draft: Settings,
    pub connected: bool,
    /// 已请求独立窗口；窗口出现后由它接管草稿。
    pub popped: bool,
}

/// 页面底部的提交方式，模态与独立窗口各自收尾。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Keep,
    Apply,
    Save,
    Cancel,
}

/// 把草稿应用到运行态并写入当前模式的配置，不结束编辑。
fn apply(ui: &mut Ui<'_>, chat: &mut Chat, settings: Settings) {
    let old_carry = chat.preferences.committed_reading().carry_draft;
    settings.apply(chat);
    if old_carry != settings.reading.carry_draft {
        crate::chat::composer::drafts::mode_changed(chat, old_carry, settings.reading.carry_draft);
    }
    settings.display.apply(ui);
    chat.preferences.store.save(ui, settings);
}

/// 保存草稿到当前模式，并结束编辑。
pub fn commit(ui: &mut Ui<'_>, chat: &mut Chat, settings: Settings) {
    apply(ui, chat, settings);
    chat.preferences.editor = None;
}

/// 放弃草稿：恢复已保存的外观，不再保留任何编辑。
pub fn rollback(ui: &mut Ui<'_>, chat: &mut Chat) {
    Settings::current(chat).display.apply(ui);
    chat.preferences.editor = None;
}

/// 落定页面选择；返回是否已结束编辑。
fn settle(ui: &mut Ui<'_>, chat: &mut Chat, choice: Choice) -> bool {
    match choice {
        Choice::Apply => {
            if let Some(settings) = chat.preferences.editor.as_ref().map(|e| e.draft.clone()) {
                apply(ui, chat, settings);
            }
            false
        }
        Choice::Save => {
            if let Some(settings) = chat.preferences.editor.as_ref().map(|e| e.draft.clone()) {
                commit(ui, chat, settings);
            }
            true
        }
        Choice::Cancel => {
            rollback(ui, chat);
            true
        }
        Choice::Keep => false,
    }
}

/// 对话框放在侧栏之外，缩放预览跨过窄屏断点后仍可操作。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    if ui.shortcut_pressed(Shortcut::command(',')) {
        open(ui);
    }
    let current = Settings::current(chat);
    if ui.is_dialog_open(DIALOG) && chat.preferences.editor.is_none() {
        chat.preferences.editor = Some(Editor {
            draft: current,
            connected: chat.bridge.is_some(),
            ..Editor::default()
        });
    }
    // 已请求独立窗口：窗口出现后由它接管并收起模态；还没建成或被系统销毁时
    // 保留（必要时重开）模态，草稿不会卡在只有窗口才能显示的状态。
    if chat
        .preferences
        .editor
        .as_ref()
        .is_some_and(|editor| editor.popped)
    {
        if ui.is_window_open(window()) {
            ui.close_dialog(DIALOG);
            return;
        }
        if !ui.is_dialog_open(DIALOG) {
            ui.open_dialog(DIALOG);
        }
    }
    let (before, choice) = {
        let Some(editor) = &mut chat.preferences.editor else {
            return;
        };
        let before = editor.draft.display;
        let choice = ui
            .dialog(DIALOG)
            .title(tr.preferences_title)
            .children(|ui| {
                let height = (ui.window_size().1 - 132.0).clamp(218.0, 742.0);
                editor.show(
                    ui,
                    chat.preferences.store.warning,
                    height,
                    false,
                    &mut chat.preferences.updater,
                )
            })
            .unwrap_or(Choice::Keep);
        (before, choice)
    };
    if settle(ui, chat, choice) {
        ui.close_dialog(DIALOG);
    } else if !ui.is_dialog_open(DIALOG) {
        rollback(ui, chat);
    } else if let Some(editor) = &mut chat.preferences.editor
        && before != editor.draft.display
    {
        editor.draft.display.apply(ui);
    }
}

/// 独立窗口铺满偏好页面；Esc 与标题栏关闭都回滚同一份草稿。
pub fn show_window(ui: &mut Ui<'_>, chat: &mut Chat) {
    let tr = crate::app::i18n::text(ui);
    if chat
        .preferences
        .editor
        .as_ref()
        .is_none_or(|editor| !editor.popped)
    {
        ui.close_window();
        return;
    }
    if ui.key_pressed(Key::Escape) {
        rollback(ui, chat);
        ui.close_window();
        return;
    }
    ui.set_title(tr.preferences_title);
    let before = chat
        .preferences
        .editor
        .as_ref()
        .map(|editor| editor.draft.display);
    let t = ui.theme();
    let height = (ui.window_size().1 - 28.0).max(218.0);
    let choice = ui
        .column()
        .fill()
        .bg(t.background)
        .px(16)
        .py(14)
        .children(|ui| {
            let warning = chat.preferences.store.warning;
            let editor = chat.preferences.editor.as_mut().expect("刚检查过偏好草稿");
            editor.show(ui, warning, height, true, &mut chat.preferences.updater)
        });
    if settle(ui, chat, choice) {
        ui.close_window();
    } else if let (Some(before), Some(editor)) = (before, &mut chat.preferences.editor)
        && before != editor.draft.display
    {
        editor.draft.display.apply(ui);
    }
}

impl Editor {
    fn show(
        &mut self,
        ui: &mut Ui<'_>,
        warning: Option<&str>,
        height: f32,
        popped: bool,
        updater: &mut crate::app::updater::Panel,
    ) -> Choice {
        let tr = crate::app::i18n::text(ui);
        ui.column().w_fill().h(height).gap(12).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.segmented(&mut self.page)
                    .w_fill()
                    .aria_label(tr.preferences_categories)
                    .children(|g| {
                        g.item(Page::General, tr.preferences_page_general)
                            .tooltip(tr.preferences_page_general_tip);
                        g.item(Page::Display, tr.preferences_page_display)
                            .tooltip(tr.preferences_page_display_tip);
                        g.item(Page::Chat, tr.messages)
                            .tooltip(tr.preferences_page_chat_tip);
                        g.item(Page::About, tr.preferences_page_about)
                            .tooltip(tr.preferences_page_about_tip);
                    });
                // 进入独立窗口后由窗口自身承担编辑，不再重复提供入口。
                if !popped && crate::app::windows::popout_button(ui) {
                    // 先保留模态；窗口确认存在后由 show 收起，建窗失败仍可继续编辑。
                    self.popped = true;
                    let options = options(ui);
                    ui.open_window(window(), options);
                }
            });
            if let Some(warning) = warning {
                ui.text(warning).text_sm();
            }
            let pinned = self.page == Page::Display && height >= 490.;
            if pinned {
                let large = height >= 635.;
                let preview_height = match (self.draft.reading.density, large) {
                    (Density::Plain, true) => 144,
                    (Density::Qq2008, true) => 182,
                    (Density::Compact, true) => 210,
                    (Density::Comfortable, true) => 242,
                    (Density::Plain | Density::Qq2008, false) => 110,
                    (_, false) => 156,
                };
                self.preview(ui, Some(preview_height), large);
            }
            ui.key(("preferences-page", self.page as u8), |ui| {
                ui.scroll().fill().gap(9).children(|ui| match self.page {
                    Page::General => self.general(ui),
                    Page::Display => {
                        if !pinned {
                            self.preview(ui, None, true);
                        }
                        self.display(ui);
                    }
                    Page::Chat => self.chat(ui),
                    Page::About => self.about(ui, updater),
                });
            });
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if ui
                    .button(tr.preferences_reset)
                    .ghost()
                    .tooltip(tr.preferences_reset_tip)
                    .clicked()
                {
                    self.draft = Settings::default();
                }
                ui.spacer();
                if ui
                    .button(tr.preferences_cancel)
                    .ghost()
                    .tooltip(tr.preferences_cancel_tip)
                    .clicked()
                {
                    return Choice::Cancel;
                }
                if ui
                    .button(tr.preferences_apply)
                    .tooltip(tr.preferences_apply_tip)
                    .clicked()
                {
                    return Choice::Apply;
                }
                if ui
                    .button(tr.preferences_done)
                    .primary()
                    .tooltip(tr.preferences_done_tip)
                    .clicked()
                {
                    return Choice::Save;
                }
                Choice::Keep
            })
        })
    }

    fn preview(&self, ui: &mut Ui<'_>, height: Option<u32>, include_reply: bool) {
        let tr = crate::app::i18n::text(ui);
        let t = ui.theme();
        let colors = crate::chat::shell::ChatColors::for_display(t, self.draft.display);
        ui.column()
            .w_fill()
            .when_some(height, |c, h| c.h(h))
            .bg(t.background)
            .border(1, t.border)
            .rounded(10)
            .py(8)
            .children(|ui| {
                ui.row().w_fill().px(12).items_center().children(|ui| {
                    ui.text(tr.preferences_preview).muted().text_sm();
                    ui.spacer();
                    ui.text(format!("{} px", Font::pixels(ui)))
                        .muted()
                        .text_sm();
                });
                let example = |ui: &mut Ui<'_>| {
                    crate::chat::history::preview(
                        ui,
                        self.draft.reading,
                        colors,
                        !self.draft.hide_avatars,
                        include_reply,
                    );
                };
                // 调整字号和组间距时，固定示例区域，避免滑条在指针下移动。
                if height.is_some() {
                    ui.scroll().fill().children(example);
                } else {
                    example(ui);
                }
            });
    }

    fn toggle(ui: &mut Ui<'_>, on: &mut bool, label: &str, hint: Option<&str>) {
        Self::toggle_row(ui, on, label, hint, None, |_| {});
    }

    /// 不显示常驻说明、只用 hover tooltip 补充信息的开关。
    fn toggle_tip(ui: &mut Ui<'_>, on: &mut bool, label: &str, tip: &str) {
        Self::toggle_row(ui, on, label, None, Some(tip), |_| {});
    }

    /// 一行开关：标签与说明在左，开关在右；可在开关左侧附带下拉框、数字框等控件。
    fn toggle_with(
        ui: &mut Ui<'_>,
        on: &mut bool,
        label: &str,
        hint: Option<&str>,
        controls: impl FnOnce(&mut Ui<'_>),
    ) {
        Self::toggle_row(ui, on, label, hint, None, controls);
    }

    fn toggle_with_tip(
        ui: &mut Ui<'_>,
        on: &mut bool,
        label: &str,
        hint: Option<&str>,
        tip: &str,
        controls: impl FnOnce(&mut Ui<'_>),
    ) {
        Self::toggle_row(ui, on, label, hint, Some(tip), controls);
    }

    fn toggle_row(
        ui: &mut Ui<'_>,
        on: &mut bool,
        label: &str,
        hint: Option<&str>,
        tip: Option<&str>,
        controls: impl FnOnce(&mut Ui<'_>),
    ) {
        // 只有显式传入的补充提示才挂 tooltip；标签和已经可见的常驻说明都不再复制成气泡。
        let ((), row) = ui
            .row()
            .w_fill()
            .gap(10)
            .items_center()
            .children_with_response(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    if let Some(tip) = tip {
                        ui.text(label).tooltip(tip);
                    } else {
                        ui.text(label);
                    }
                    if let Some(hint) = hint {
                        ui.text(hint).text_sm().muted();
                    }
                });
                controls(ui);
                let switch = ui.switch(on, "").aria_label(label);
                if let Some(tip) = tip {
                    switch.tooltip(tip);
                } else if let Some(hint) = hint {
                    // 常驻说明已经显示在标签下方；关联给辅助技术，但不再重复弹出同样的文字。
                    switch.aria_description(hint);
                }
            });
        if row.hovered() {
            ui.set_cursor(cpui::CursorIcon::Pointer);
        }
        if row.clicked() {
            *on = !*on;
        }
    }

    fn font_input(ui: &mut Ui<'_>, font: &mut Font, mut px: u8) {
        let tr = crate::app::i18n::text(ui);
        let label = tr.preferences_font;
        if ui
            .number_input(&mut px, Font::MIN..=Font::MAX)
            .steppers_around()
            .w(64)
            .aria_label(label)
            .tooltip(tr.preferences_font_hint)
            .changed()
        {
            *font = Font::Pixels(px);
        }
    }
}
