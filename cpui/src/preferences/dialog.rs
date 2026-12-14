use crate::preferences::{
    Alerts, Chat, DIALOG, Density, Display, Font, Language, SendKey, Settings, Zoom,
};
use crate::shell::AvatarShape;
use cpui::{FileDialog, IconName, Key, Options, Shortcut, Ui, Window};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    General,
    Display,
    Chat,
}

/// 下载目录只用窗口选择器写入，结果按固定 key 取回。
const DOWNLOAD_DIR: &str = "preferences-download-dir";

/// 偏好在独立窗口里的身份：同名窗口反复打开只会聚焦已开的那份。
pub fn window() -> Window {
    Window::named(DIALOG)
}

fn options(ui: &Ui<'_>) -> Options {
    let tr = crate::i18n::text(ui);
    Options::new(tr.preferences_title)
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
    connected: bool,
    /// 已请求独立窗口；窗口出现后由它接管草稿。
    pub popped: bool,
}

/// 页面底部的提交方式，模态与独立窗口各自收尾。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Keep,
    Save,
    Cancel,
}

/// 保存草稿到当前模式，并结束编辑。
pub fn commit(ui: &mut Ui<'_>, chat: &mut Chat, settings: Settings) {
    settings.apply(chat);
    settings.display.apply(ui);
    chat.preferences.store.save(ui, settings);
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
    let tr = crate::i18n::text(ui);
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
                editor.show(ui, chat.preferences.store.warning, height, false)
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
    let tr = crate::i18n::text(ui);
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
            editor.show(ui, warning, height, true)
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
    ) -> Choice {
        let tr = crate::i18n::text(ui);
        ui.column().w_fill().h(height).gap(12).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.segmented(&mut self.page)
                    .w_fill()
                    .aria_label(tr.preferences_categories)
                    .children(|g| {
                        g.item(Page::General, tr.preferences_page_general);
                        g.item(Page::Display, tr.preferences_page_display);
                        g.item(Page::Chat, tr.messages);
                    });
                // 进入独立窗口后由窗口自身承担编辑，不再重复提供入口。
                if !popped
                    && ui
                        .button(tr.preferences_popout)
                        .ghost()
                        .icon(IconName::ExternalLink)
                        .icon_only()
                        .tooltip(tr.preferences_popout)
                        .clicked()
                {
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
                });
            });
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if ui.button(tr.preferences_reset).ghost().clicked() {
                    self.draft = Settings::default();
                }
                ui.spacer();
                if ui.button(tr.preferences_cancel).ghost().clicked() {
                    return Choice::Cancel;
                }
                if ui.button(tr.preferences_done).primary().clicked() {
                    return Choice::Save;
                }
                Choice::Keep
            })
        })
    }

    fn general(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::i18n::text(ui);
        let s = &mut self.draft;
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(tr.preferences_language_label).font_medium();
            ui.spacer();
            ui.select(
                &mut s.lang,
                &[
                    (Language::Config, tr.preferences_language_config),
                    (Language::Simplified, "简体中文"),
                    (Language::Traditional, "繁體中文"),
                    (Language::English, "English"),
                    (Language::Japanese, "日本語"),
                    (Language::Korean, "한국어"),
                ],
            )
            .w(156)
            .aria_label(tr.preferences_language_aria)
            .tooltip(tr.preferences_language_hint);
        });
        ui.text(tr.preferences_zoom).font_medium();
        ui.segmented(&mut s.display.zoom)
            .w_fill()
            .aria_label(tr.preferences_zoom)
            .children(|g| {
                g.item(Zoom::Small, "90%");
                g.item(Zoom::Normal, "100%");
                g.item(Zoom::Large, "110%");
            });
        let mut rail = !s.hide_rail;
        if ui.switch(&mut rail, tr.preferences_show_rail).changed() {
            s.hide_rail = !rail;
        }
        let mut badges = !s.hide_badges;
        if ui.switch(&mut badges, tr.preferences_show_badges).changed() {
            s.hide_badges = !badges;
        }
        if badges {
            ui.segmented(&mut s.count_messages)
                .w_fill()
                .aria_label(tr.preferences_badge_unit)
                .children(|group| {
                    group.item(false, tr.preferences_badge_rooms);
                    group.item(true, tr.preferences_badge_messages);
                });
        }
        ui.switch(&mut s.hide_previews, tr.preferences_hide_previews);
        ui.text(tr.preferences_hide_previews_hint).muted().text_sm();
        ui.switch(&mut s.hide_images, tr.preferences_hide_images);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            let mut avatars = !s.hide_avatars;
            if ui.switch(&mut avatars, tr.preferences_avatars).changed() {
                s.hide_avatars = !avatars;
            }
            ui.spacer();
            ui.select(
                &mut s.reading.avatar_shape,
                &[
                    (AvatarShape::Circle, tr.preferences_avatar_circle),
                    (AvatarShape::Rounded, tr.preferences_avatar_rounded),
                ],
            )
            .w(144)
            .aria_label(tr.preferences_avatar_shape)
            .tooltip(tr.preferences_avatar_shape);
        });
        let mut speaker = !s.reading.hide_speaker_avatar;
        if ui.switch(&mut speaker, tr.preferences_speaker).changed() {
            s.reading.hide_speaker_avatar = !speaker;
        }
        if self.connected {
            ui.text(tr.preferences_avatars_hint).muted().text_sm();
            if cfg!(windows) {
                let mut tray = !s.reading.quit_on_close;
                if ui.switch(&mut tray, tr.preferences_tray).changed() {
                    s.reading.quit_on_close = !tray;
                }
            }
        }
        // 会话列表与托盘的新选项放在页面末尾，既有控件的位置保持不变。
        Self::toggle(
            ui,
            &mut s.reading.show_unread_badge,
            tr.preferences_show_unread_badge,
            None,
        );
        Self::toggle(
            ui,
            &mut s.reading.sort_priority,
            tr.preferences_sort_priority,
            None,
        );
        Self::toggle(
            ui,
            &mut s.reading.clean_group_names,
            tr.preferences_clean_group_names,
            None,
        );
    }

    fn theme(ui: &mut Ui<'_>, d: &mut Display) {
        let tr = crate::i18n::text(ui);
        let system_dark = ui.theme().is_dark();
        let palette = |dark| {
            if dark {
                (
                    tr.preferences_dark_palette,
                    tr.preferences_dark_slate,
                    tr.preferences_dark_black,
                )
            } else {
                (
                    tr.preferences_light_palette,
                    tr.preferences_light_default,
                    tr.preferences_light_white,
                )
            }
        };
        let dark = d.dark.unwrap_or(system_dark);
        let (_, standard, ica) = palette(dark);
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(tr.preferences_theme).font_medium();
            ui.spacer();
            ui.text(if d.ica(dark) { ica } else { standard })
                .text_sm()
                .muted();
        });
        ui.row().w_fill().children(|ui| {
            let width = ui.available_width();
            ui.segmented(&mut d.dark)
                .w_fill()
                .aria_label(tr.preferences_theme)
                .children(|g| {
                    g.item(None, tr.preferences_theme_system);
                    g.item(Some(true), tr.preferences_theme_dark);
                    g.item(Some(false), tr.preferences_theme_light);
                });
            // 配色按钮独立于分段选择。系统项沿用当前生效的明暗，不写死模式。
            for (index, mode) in [None, Some(true), Some(false)].into_iter().enumerate() {
                if mode.is_none() && d.dark.is_some() {
                    continue;
                }
                let dark = mode.unwrap_or(system_dark);
                let (label, standard, ica) = palette(dark);
                let name = if mode.is_none() {
                    format!("{} · {label}", tr.preferences_theme_system)
                } else {
                    label.to_owned()
                };
                let right = width * (2 - index) as f32 / 3.0 + 3.0;
                ui.key(("theme-palette", mode, dark), |ui| {
                    let trigger = ui
                        .row()
                        .absolute()
                        .right(right)
                        .inset_y(0)
                        .items_center()
                        .children(|ui| {
                            ui.button(&name)
                                .ghost()
                                .small()
                                .icon(IconName::ChevronDown)
                                .icon_only()
                                .tooltip(&name)
                                .response()
                        });
                    ui.dropdown_menu(&trigger).children(|ui| {
                        ui.menu_label(label);
                        for (use_ica, title) in [(false, standard), (true, ica)] {
                            if ui
                                .menu_item(title)
                                .when(d.ica(dark) == use_ica, |item| item.icon(IconName::Check))
                                .clicked()
                            {
                                d.dark = mode;
                                if dark {
                                    d.ica_black = use_ica;
                                } else {
                                    d.ica_white = use_ica;
                                }
                            }
                        }
                    });
                });
            }
        });
    }

    fn preview(&self, ui: &mut Ui<'_>, height: Option<u32>, include_reply: bool) {
        let tr = crate::i18n::text(ui);
        let t = ui.theme();
        let colors = crate::shell::ChatColors::new(t, self.draft.display.ica(t.is_dark()));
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
                    crate::history::preview(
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
        let ((), row) = ui
            .row()
            .w_fill()
            .gap(10)
            .items_center()
            .children_with_response(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(label);
                    if let Some(hint) = hint {
                        ui.text(hint).text_sm().muted();
                    }
                });
                ui.switch(on, "").aria_label(label);
            });
        if row.hovered() {
            ui.set_cursor(cpui::CursorIcon::Pointer);
        }
        if row.clicked() {
            *on = !*on;
        }
    }

    fn display(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::i18n::text(ui);
        let d = &mut self.draft.display;
        Self::theme(ui, d);
        let narrow = ui.available_width() < 24.0 * ui.theme().font_size;
        let mut px = Font::pixels(ui);
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(tr.preferences_reading).font_semibold();
            ui.spacer();
            let mut system = d.font == Font::System;
            if ui.switch(&mut system, tr.preferences_system).changed() {
                d.font = if system {
                    Font::System
                } else {
                    Font::Pixels(px)
                };
            }
            if !narrow {
                Self::font_input(ui, &mut d.font, px);
            }
        });
        if narrow {
            Self::font_input(ui, &mut d.font, px);
        }
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.text("12").muted().text_sm();
            if ui
                .slider(&mut px, Font::MIN..=Font::MAX)
                .w_fill()
                .step(1)
                .aria_label(tr.preferences_font)
                .tooltip(tr.preferences_font_hint)
                .changed()
            {
                d.font = Font::Pixels(px);
            }
            ui.text("20").muted().text_sm();
        });
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
        let r = &mut self.draft.reading;
        ui.text(tr.preferences_density).font_semibold();
        let choices = [
            (Density::Comfortable, tr.preferences_density_comfortable),
            (Density::Compact, tr.preferences_density_compact),
            (Density::Plain, tr.preferences_density_plain),
            (Density::Qq2008, "QQ 2008"),
        ];
        if narrow {
            ui.select(&mut r.density, &choices)
                .w_fill()
                .aria_label(tr.preferences_density);
        } else {
            ui.segmented(&mut r.density)
                .w_fill()
                .aria_label(tr.preferences_density)
                .children(|g| {
                    for (density, name) in choices {
                        g.item(density, name);
                    }
                });
        }
        Self::toggle(
            ui,
            &mut r.merge,
            tr.preferences_merge,
            Some(tr.preferences_merge_hint),
        );
        Self::toggle(
            ui,
            &mut r.compact_avatars,
            tr.preferences_compact_avatars,
            None,
        );
        if r.density.text_only() {
            let mut right = !r.left_align_self;
            Self::toggle(ui, &mut right, tr.preferences_own_right, None);
            r.left_align_self = !right;
        }
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(tr.preferences_gap).font_medium().w_fill();
            ui.number_input(&mut r.extra_gap, 0..=24)
                .steppers_around()
                .w(64)
                .aria_label(tr.preferences_gap);
        });
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text("0").text_sm().muted();
            ui.slider(&mut r.extra_gap, 0..=24)
                .step(1)
                .w_fill()
                .aria_label(tr.preferences_gap);
            ui.text("24").text_sm().muted();
        });
        Self::toggle(ui, &mut d.reduce_motion, tr.preferences_reduce_motion, None);
    }

    fn font_input(ui: &mut Ui<'_>, font: &mut Font, mut px: u8) {
        let label = crate::i18n::text(ui).preferences_font;
        if ui
            .number_input(&mut px, Font::MIN..=Font::MAX)
            .steppers_around()
            .w(64)
            .aria_label(label)
            .changed()
        {
            *font = Font::Pixels(px);
        }
    }

    fn chat(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::i18n::text(ui);
        let s = &mut self.draft;
        ui.text(tr.send_shortcut).font_medium();
        ui.segmented(&mut s.send_key)
            .w_fill()
            .aria_label(tr.send_shortcut)
            .children(|g| {
                g.item(SendKey::Enter, "Enter");
                g.item(SendKey::CtrlEnter, "Ctrl+Enter");
                g.item(SendKey::ShiftEnter, "Shift+Enter");
            });
        ui.text(if s.send_key == SendKey::Enter {
            tr.preferences_send_hint_shift_enter
        } else {
            tr.preferences_send_hint_enter
        })
        .muted()
        .text_sm();
        let mut links = !s.reading.disable_links;
        if ui.switch(&mut links, tr.preferences_links).changed() {
            s.reading.disable_links = !links;
        }
        ui.switch(&mut s.reading.pangu_spacing, tr.preferences_pangu);
        Self::toggle(
            ui,
            &mut s.reading.pangu_send,
            tr.preferences_pangu_send,
            Some(tr.preferences_pangu_send_hint),
        );
        let mut detect = !s.reading.disable_type_detection;
        if ui
            .switch(&mut detect, tr.preferences_type_detection)
            .changed()
        {
            s.reading.disable_type_detection = !detect;
        }
        ui.text(tr.preferences_alerts).font_medium();
        ui.segmented(&mut s.alerts)
            .w_fill()
            .aria_label(tr.preferences_alerts)
            .children(|g| {
                g.item(Alerts::Off, tr.preferences_alerts_off);
                g.item(Alerts::Direct, tr.preferences_alerts_direct);
                g.item(Alerts::All, tr.preferences_alerts_all);
            });
        if s.alerts != Alerts::Off {
            ui.switch(&mut s.quiet_nights, tr.preferences_quiet_nights);
            ui.text(tr.preferences_quiet_nights_hint).muted().text_sm();
        }
        // 手改配置可能落在范围外：渲染前归一，下拉不会出现空选。
        s.reading.notify_level = s.reading.notify_level.clamp(1, 5);
        ui.row().w_fill().items_center().gap(12).children(|ui| {
            ui.text(tr.preferences_notify_level).font_medium().w_fill();
            ui.select(
                &mut s.reading.notify_level,
                &[(1, "1"), (2, "2"), (3, "3"), (4, "4"), (5, "5")],
            )
            .w(72)
            .aria_label(tr.preferences_notify_level);
        });
        ui.text(tr.preferences_notify_level_hint).muted().text_sm();
        let mut count_all = !s.reading.mute_all;
        if ui.switch(&mut count_all, tr.preferences_mute_all).changed() {
            s.reading.mute_all = !count_all;
        }
        ui.text(tr.preferences_mute_all_hint).muted().text_sm();
        let mut automatic = !s.reading.manual_images;
        if ui
            .switch(&mut automatic, tr.preferences_auto_images)
            .changed()
        {
            s.reading.manual_images = !automatic;
        }
        let mut thumbnails = !s.reading.original_images;
        if ui
            .switch(&mut thumbnails, tr.preferences_thumbnails)
            .changed()
        {
            s.reading.original_images = !thumbnails;
        }
        ui.text(tr.preferences_thumbnails_hint).muted().text_sm();
        let mut paging = !s.reading.single_image;
        if ui.switch(&mut paging, tr.preferences_paging).changed() {
            s.reading.single_image = !paging;
        }
        let mut gestures = !s.reading.disable_gestures;
        if ui.switch(&mut gestures, tr.preferences_gestures).changed() {
            s.reading.disable_gestures = !gestures;
        }
        Self::toggle(
            ui,
            &mut s.reading.newest_stickers,
            tr.preferences_newest_stickers,
            None,
        );
        Self::toggle(
            ui,
            &mut s.reading.preload_older,
            tr.preferences_preload_older,
            None,
        );
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
        ui.text(tr.preferences_download_dir).font_semibold();
        // 只展示生效目录，不给手填入口：路径由窗口选择器写入，点完成才落盘。
        ui.text(
            crate::transfers::resolve_download_dir(&s.download_dir)
                .display()
                .to_string(),
        )
        .muted()
        .text_sm()
        .truncate();
        ui.text(tr.preferences_download_dir_hint).muted().text_sm();
        let mut pick = false;
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            pick = ui.button(tr.preferences_download_dir_choose).clicked();
            if !s.download_dir.trim().is_empty()
                && ui
                    .button(tr.preferences_download_dir_restore)
                    .ghost()
                    .clicked()
            {
                s.download_dir.clear();
            }
        });
        if let Some([folder]) = ui.file_dialog_result(DOWNLOAD_DIR) {
            s.download_dir = folder.display().to_string();
        }
        if pick {
            ui.show_file_dialog(
                DOWNLOAD_DIR,
                FileDialog::open_folder().title(tr.preferences_download_dir_choose),
            );
        }
    }
}
