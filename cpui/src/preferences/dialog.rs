use super::{Alerts, Chat, DIALOG, Font, Language, SendKey, Settings, Zoom};
use cpui::{Shortcut, Ui};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    General,
    Display,
    Chat,
}

#[derive(Default)]
pub struct Editor {
    page: Page,
    draft: Settings,
    avatars: Option<bool>,
}

/// 对话框放在侧栏之外，缩放预览跨过窄屏断点后仍可操作。
pub fn show(ui: &mut Ui<'_>, chat: &mut Chat) {
    if ui.shortcut_pressed(Shortcut::command(',')) {
        ui.open_dialog(DIALOG);
    }
    let current = Settings::current(chat);
    if ui.is_dialog_open(DIALOG) && chat.preferences.editor.is_none() {
        chat.preferences.editor = Some(Editor {
            draft: current,
            avatars: chat.bridge.as_ref().map(|bridge| bridge.avatars.enabled()),
            ..Editor::default()
        });
    }
    let Some(editor) = &mut chat.preferences.editor else {
        return;
    };
    let before = editor.draft.display;
    let save = ui
        .dialog(DIALOG)
        .title("偏好设置")
        .children(|ui| editor.show(ui, chat.preferences.store.warning));
    if save == Some(true) {
        let settings = editor.draft;
        if let (Some(enabled), Some(bridge)) = (editor.avatars, &chat.bridge) {
            bridge.avatars.set_enabled(enabled);
        }
        settings.apply(chat);
        settings.display.apply(ui);
        chat.preferences.store.save(ui, settings);
        chat.preferences.editor = None;
        ui.close_dialog(DIALOG);
    } else if !ui.is_dialog_open(DIALOG) {
        current.display.apply(ui);
        chat.preferences.editor = None;
    } else if before != editor.draft.display {
        editor.draft.display.apply(ui);
    }
}

impl Editor {
    fn show(&mut self, ui: &mut Ui<'_>, warning: Option<&str>) -> bool {
        let height = (ui.window_size().1 - 144.0).clamp(218.0, 398.0);
        ui.column().w_fill().h(height).gap(12).children(|ui| {
            ui.segmented(&mut self.page)
                .w_fill()
                .aria_label("偏好分类")
                .children(|g| {
                    g.item(Page::General, "常用");
                    g.item(Page::Display, "外观");
                    g.item(Page::Chat, "消息");
                });
            if let Some(warning) = warning {
                ui.text(warning).text_sm();
            }
            ui.scroll().fill().gap(12).children(|ui| match self.page {
                Page::General => self.general(ui),
                Page::Display => self.display(ui),
                Page::Chat => self.chat(ui),
            });
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if ui.button("恢复默认").ghost().clicked() {
                    self.draft = Settings::default();
                    self.avatars = self.avatars.map(|_| false);
                }
                ui.spacer();
                if ui.button("取消").ghost().clicked() {
                    ui.close_dialog(DIALOG);
                }
                ui.button("完成").primary().clicked()
            })
        })
    }

    fn general(&mut self, ui: &mut Ui<'_>) {
        let s = &mut self.draft;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text("控件语言 / Language").font_medium();
            ui.select(
                &mut s.lang,
                &[
                    (Language::Config, "跟随配置"),
                    (Language::Simplified, "简体中文"),
                    (Language::Traditional, "繁體中文"),
                    (Language::English, "English"),
                    (Language::Japanese, "日本語"),
                    (Language::Korean, "한국어"),
                ],
            )
            .w_fill()
            .aria_label("控件语言")
            .tooltip("用于清除按钮、编辑菜单等内置控件。未配置 lang 时默认简体中文。");
        });
        ui.text("界面缩放").font_medium();
        ui.segmented(&mut s.display.zoom)
            .w_fill()
            .aria_label("界面缩放")
            .children(|g| {
                g.item(Zoom::Small, "90%");
                g.item(Zoom::Normal, "100%");
                g.item(Zoom::Large, "110%");
            });
        let mut rail = !s.hide_rail;
        if ui.switch(&mut rail, "显示聊天分组栏").changed() {
            s.hide_rail = !rail;
        }
        let mut badges = !s.hide_badges;
        if ui.switch(&mut badges, "显示分组未读徽标").changed() {
            s.hide_badges = !badges;
        }
        ui.switch(&mut s.hide_previews, "隐藏会话预览");
        ui.text("会话列表不显示消息和草稿正文。").muted().text_sm();
        ui.switch(&mut s.hide_images, "隐藏聊天图片");
        if let Some(avatars) = &mut self.avatars {
            ui.switch(avatars, "加载可见头像");
            ui.text("仅本次运行。向 QQ 官方服务请求用户和群头像，关闭后清空缓存。")
                .muted()
                .text_sm();
        }
    }

    fn display(&mut self, ui: &mut Ui<'_>) {
        let d = &mut self.draft.display;
        ui.text("主题").font_medium();
        ui.segmented(&mut d.dark)
            .w_fill()
            .aria_label("主题")
            .children(|g| {
                g.item(false, "浅色");
                g.item(true, "深色");
            });
        ui.text("字号").font_medium();
        ui.segmented(&mut d.font)
            .w_fill()
            .aria_label("字号")
            .children(|g| {
                g.item(Font::System, "跟随系统");
                g.item(Font::Normal, "标准");
                g.item(Font::Large, "较大");
            });
        ui.text("聊天密度").font_medium();
        ui.segmented(&mut self.draft.compact)
            .w_fill()
            .aria_label("聊天密度")
            .children(|g| {
                g.item(false, "舒适");
                g.item(true, "紧凑");
            });
        ui.switch(&mut d.reduce_motion, "减少界面动效");
    }

    fn chat(&mut self, ui: &mut Ui<'_>) {
        let s = &mut self.draft;
        ui.text("发送快捷键").font_medium();
        ui.segmented(&mut s.send_key)
            .w_fill()
            .aria_label("发送快捷键")
            .children(|g| {
                g.item(SendKey::Enter, "Enter");
                g.item(SendKey::CtrlEnter, "Ctrl+Enter");
                g.item(SendKey::ShiftEnter, "Shift+Enter");
            });
        ui.text(if s.send_key == SendKey::Enter {
            "Shift + Enter 换行"
        } else {
            "Enter 换行"
        })
        .muted()
        .text_sm();
        ui.text("新消息提醒").font_medium();
        ui.segmented(&mut s.alerts)
            .w_fill()
            .aria_label("新消息提醒")
            .children(|g| {
                g.item(Alerts::Off, "关闭");
                g.item(Alerts::Direct, "仅私聊");
                g.item(Alerts::All, "全部");
            });
        if s.alerts != Alerts::Off {
            ui.switch(&mut s.quiet_nights, "夜间免打扰 · 22:00–08:00");
            ui.text("前台提示条数，后台提醒窗口。已静音会话除外。")
                .muted()
                .text_sm();
        }
    }
}
