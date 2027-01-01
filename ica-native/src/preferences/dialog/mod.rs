//! 偏好设置的模态与独立窗口：页面切换、草稿提交和实时外观预览。

mod about;
mod cache_overview;
mod chat;
mod display;
mod font_rendering;
mod general;
mod image_filename;
mod media;
mod noticer;
mod notifications;
mod storage;
#[cfg(test)]
mod tests;

use crate::preferences::{
    Chat, DIALOG, Density, Display, DisplayUi, Font, FontAntialias, FontUi, Settings, SettingsExt,
    sync_font_rendering,
};
use cpui::{IconName, Key, Options, Place, Shortcut, Ui, Window};

const CONFIRM_CLOSE: &str = "preferences-confirm-close";

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    General,
    Display,
    FontRendering,
    Chat,
    Notifications,
    Media,
    Storage,
    Cache,
    Noticer,
    About,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum PreviewPage {
    #[default]
    Messages,
    RoomList,
}

/// 偏好在独立窗口里的身份：同名窗口反复打开只会聚焦已开的那份。
pub fn window() -> Window {
    Window::named(DIALOG)
}

/// 独立偏好窗默认内容尺寸：比旧版 520 适当加宽，分类按钮仍可自动折行。
const DEFAULT_WIDTH: f32 = 620.0;
const DEFAULT_HEIGHT: f32 = 720.0;
const MIN_WIDTH: f32 = 380.0;
const MIN_HEIGHT: f32 = 480.0;
/// 系统标题栏和边框占用的逻辑像素余量，避免内容区刚好等于工作区时外框越界。
const FRAME_WIDTH: f32 = 32.0;
const FRAME_HEIGHT: f32 = 56.0;

/// 默认窗口尺寸与缩放下限；没有工作区信息时沿用默认值，否则同时受可用视口约束。
#[derive(Debug, Clone, Copy, PartialEq)]
struct WindowSizing {
    default_size: (f32, f32),
    min_size: (f32, f32),
}

fn window_sizing(work_area: Option<(f32, f32)>) -> WindowSizing {
    let (available_width, available_height) =
        work_area.map_or((f32::INFINITY, f32::INFINITY), |(width, height)| {
            (
                (width - FRAME_WIDTH).max(0.0),
                (height - FRAME_HEIGHT).max(0.0),
            )
        });
    let min_width = MIN_WIDTH.min(available_width);
    let min_height = MIN_HEIGHT.min(available_height);
    WindowSizing {
        default_size: (
            DEFAULT_WIDTH.min(available_width).max(min_width),
            DEFAULT_HEIGHT.min(available_height).max(min_height),
        ),
        min_size: (min_width, min_height),
    }
}

/// 使用主窗当前所在显示器的工作区；离屏环境没有显示器时退回默认尺寸。
fn work_area(ui: &Ui<'_>) -> Option<(f32, f32)> {
    let monitor = ui.window_monitor().or_else(|| {
        ui.monitors()
            .iter()
            .find(|monitor| monitor.primary)
            .copied()
    })?;
    Some((monitor.work_area.w, monitor.work_area.h))
}

fn options(ui: &Ui<'_>) -> Options {
    let tr = crate::app::i18n::text(ui);
    let sizing = window_sizing(work_area(ui));
    crate::app::windows::options(tr.preferences_title)
        .size(sizing.default_size.0, sizing.default_size.1)
        .min_size(sizing.min_size.0, sizing.min_size.1)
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

/// 从外部菜单直接打开关于页，避免用户再进入偏好设置后手动切换页面。
pub fn open_about(ui: &mut Ui<'_>, chat: &mut Chat) {
    open(ui);
    if chat.preferences.editor.is_none() {
        chat.preferences.editor = Some(create(chat));
    }
    if let Some(editor) = &mut chat.preferences.editor {
        editor.page = Page::About;
    }
}

/// 账号配置只在连接模式下用于通知草稿；弹出窗口和主窗共享这一份编辑状态。
fn create(chat: &Chat) -> Editor {
    let selected = chat.rooms.get(chat.selected).map_or(1, |r| r.account);
    Editor {
        draft: Settings::current(chat),
        connected: chat.bridge.is_some(),
        noticer: chat
            .bridge
            .as_ref()
            .and_then(|_| chat.preferences.store.notification_settings())
            .map(|settings| noticer::Panel::new(settings, selected)),
        ..Editor::default()
    }
}

pub fn open_noticer(ui: &mut Ui<'_>, chat: &mut Chat, room: Option<usize>) {
    if chat.bridge.is_none() {
        return;
    }
    if chat.preferences.editor.is_none() {
        chat.preferences.editor = Some(create(chat));
    }
    let Some(editor) = chat.preferences.editor.as_mut() else {
        return;
    };
    let Some(panel) = editor.noticer.as_mut() else {
        ui.toast("未加载可写的 Bridge 配置").warning();
        return;
    };
    if let Some(index) = room {
        let Some(r) = chat.rooms.get(index) else {
            return;
        };
        if let Err(error) = panel.add_room(r.account, r.remote_id, &r.name) {
            ui.toast(error).warning();
        }
    }
    editor.page = Page::Noticer;
    open(ui);
    ui.waker().wake();
}

#[derive(Default)]
pub struct Editor {
    page: Page,
    preview_page: PreviewPage,
    font_comparison: font_rendering::Comparison,
    editing_custom_image_filename: bool,
    cache_overview: cache_overview::Panel,
    noticer: Option<noticer::Panel>,
    pub draft: Settings,
    pub connected: bool,
    /// 已请求独立窗口；窗口出现后由它接管草稿。
    popped: bool,
}

/// 页面底部的提交方式，模态与独立窗口各自收尾。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Keep,
    Restart,
    Apply,
    Done,
    Cancel,
}

/// 把草稿应用到运行态并写入当前模式的配置，不结束编辑。
fn apply(ui: &mut Ui<'_>, chat: &mut Chat, settings: Settings, saved: bool) {
    let old_carry = chat.preferences.committed_reading().carry_draft;
    settings.apply(chat);
    if old_carry != settings.reading.carry_draft {
        crate::chat::composer::drafts::mode_changed(chat, old_carry, settings.reading.carry_draft);
    }
    settings.display.apply(ui);
    if !saved {
        chat.preferences.store.save(ui, settings);
    }
}

/// 放弃草稿：恢复已保存的外观，不再保留任何编辑。
fn rollback(ui: &mut Ui<'_>, chat: &mut Chat) {
    Settings::current(chat).display.apply(ui);
    chat.preferences.editor = None;
    sync_font_rendering(ui, chat);
    ui.waker().wake();
}

/// 落定页面选择；返回是否已结束编辑。
fn settle(ui: &mut Ui<'_>, chat: &mut Chat, choice: Choice) -> bool {
    match choice {
        Choice::Apply | Choice::Done => {
            if let Some(settings) = chat.preferences.editor.as_ref().map(|e| e.draft.clone()) {
                if settings.image_filename.timestamp
                    && super::image_filename::format_timestamp(
                        &chrono::Local::now(),
                        &settings.image_filename.format,
                    )
                    .is_none()
                {
                    ui.toast(crate::app::i18n::text(ui).preferences_image_filename_invalid)
                        .warning();
                    return false;
                }
                let mut saved = false;
                if let Some(editor) = &mut chat.preferences.editor
                    && let Some(panel) = &mut editor.noticer
                    && panel.dirty()
                {
                    if panel.unfinished() {
                        editor.page = Page::Noticer;
                        ui.toast("请先确认或取消房间或令牌编辑").warning();
                        return false;
                    }
                    let Some(bridge) = &mut chat.bridge else {
                        return false;
                    };
                    match chat
                        .preferences
                        .store
                        .save_notifications(&panel.draft, &settings)
                    {
                        Ok(cfg) => {
                            panel.committed();
                            bridge.reload_noticer(&cfg);
                            saved = true;
                            ui.toast(if cfg.noticer.enabled {
                                "配置已保存，正在启动 Noticer"
                            } else {
                                "配置已保存，Noticer 已停用"
                            });
                        }
                        Err(error) => {
                            editor.page = Page::Noticer;
                            ui.toast(error).warning();
                            return false;
                        }
                    }
                }
                apply(ui, chat, settings, saved);
            }
            let done = choice == Choice::Done;
            if done {
                chat.preferences.editor = None;
            }
            done
        }
        Choice::Cancel => {
            rollback(ui, chat);
            true
        }
        Choice::Restart => {
            if let (Some(bridge), Some(cfg)) =
                (chat.bridge.as_mut(), chat.preferences.store.saved_config())
            {
                bridge.reload_noticer(&cfg);
                ui.request_repaint();
            }
            false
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
    if ui.is_dialog_open(DIALOG) && chat.preferences.editor.is_none() {
        chat.preferences.editor = Some(create(chat));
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
    let saved_display = chat.preferences.display;
    let (before, choice) = {
        let Some(editor) = &mut chat.preferences.editor else {
            return;
        };
        let before = editor.draft.display;
        let choice = wide_modal(ui, tr.preferences_title, |ui, height| {
            editor.show(
                ui,
                chat.preferences.store.warning,
                height,
                false,
                saved_display,
                PanelContext {
                    bridge: chat.bridge.as_ref(),
                    rooms: &chat.rooms,
                    updater: &mut chat.preferences.updater,
                },
            )
        })
        .unwrap_or(Choice::Keep);
        (before, choice)
    };
    if ui.dialog_dismissed(DIALOG)
        && chat.preferences.editor.as_ref().is_some_and(|editor| {
            editor.draft != Settings::current(chat)
                || editor.noticer.as_ref().is_some_and(noticer::Panel::dirty)
        })
    {
        // 遮罩点击和 Esc 由 CPUI 消费；重开原面板以保留页签、草稿与实时预览。
        ui.open_dialog(DIALOG);
        ui.open_dialog(CONFIRM_CLOSE);
        ui.request_repaint();
    }
    let choice = if ui.is_dialog_open(CONFIRM_CLOSE) {
        confirm_close(ui)
    } else {
        choice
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
    sync_font_rendering(ui, chat);
    if before != chat.preferences.display_preview() {
        ui.waker().wake();
    }
}

fn confirm_close(ui: &mut Ui<'_>) -> Choice {
    let tr = crate::app::i18n::text(ui);
    let decision = ui
        .dialog(CONFIRM_CLOSE)
        .title(tr.preferences_unsaved_title)
        .children(|ui| {
            ui.text(tr.preferences_unsaved_hint).text_sm().muted();
            ui.flow().w_fill().gap(8).children(|ui| {
                if ui.button(tr.preferences_keep_editing).ghost().clicked() {
                    Some(Choice::Keep)
                } else if ui.button(tr.preferences_discard_and_close).clicked() {
                    Some(Choice::Cancel)
                } else if ui.button(tr.preferences_save_and_close).primary().clicked() {
                    Some(Choice::Done)
                } else {
                    None
                }
            })
        })
        .flatten();
    if decision.is_some() {
        ui.close_dialog(CONFIRM_CLOSE);
    }
    decision.unwrap_or(Choice::Keep)
}

fn wide_modal<R>(
    ui: &mut Ui<'_>,
    title: &str,
    body: impl FnOnce(&mut Ui<'_>, f32) -> R,
) -> Option<R> {
    let (window_width, window_height) = ui.window_size();
    let width = (window_width * 0.5)
        .clamp(620.0, 720.0)
        .min((window_width - 32.0).max(0.0));
    let theme = ui.theme();
    let padding = theme.spacing * 2.5;
    let title_size = theme.text_size(16);
    let height = (window_height - 32.0 - 2.0 * padding - title_size * 1.5 - 2.0 * theme.spacing)
        .clamp(0.0, 742.0);
    let opacity = ui.animate("preferences-panel", f32::from(ui.is_dialog_open(DIALOG)));

    // CPUI 0.4 的 Dialog 外壳不能设宽。保留原模态的遮罩、焦点和关闭规则，
    // 在模态分支内用居中面板替换固定宽度的外观。
    let mut shell = theme;
    shell.surface = shell.surface.alpha(0.0);
    shell.border = shell.border.alpha(0.0);
    shell.shadow = shell.shadow.alpha(0.0);
    shell.foreground = shell.foreground.alpha(0.0);
    ui.with_theme(shell, |ui| {
        ui.dialog(DIALOG).title(title).children(|ui| {
            ui.with_theme(theme, |ui| {
                ui.overlay(Place::Center)
                    .w(width)
                    .p(padding)
                    .gap(theme.spacing * 2.0)
                    .bg(theme.surface)
                    .border(1, theme.border)
                    .rounded(theme.radius_lg)
                    .shadow(40, 16, theme.shadow.alpha(theme.shadow.a * 2.5))
                    .opacity(opacity)
                    .children(|ui| {
                        ui.text(title).text_size(16).font_semibold();
                        body(ui, height)
                    })
            })
        })
    })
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
    let saved_display = chat.preferences.display;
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
            editor.show(
                ui,
                warning,
                height,
                true,
                saved_display,
                PanelContext {
                    bridge: chat.bridge.as_ref(),
                    rooms: &chat.rooms,
                    updater: &mut chat.preferences.updater,
                },
            )
        });
    if settle(ui, chat, choice) {
        ui.close_window();
    } else if let (Some(before), Some(editor)) = (before, &mut chat.preferences.editor)
        && before != editor.draft.display
    {
        editor.draft.display.apply(ui);
    }
    sync_font_rendering(ui, chat);
    if before != Some(chat.preferences.display_preview()) {
        ui.waker().wake();
    }
}

struct PanelContext<'a> {
    bridge: Option<&'a crate::bridge::Bridge>,
    rooms: &'a [crate::model::Room],
    updater: &'a mut crate::app::updater::Panel,
}

impl Editor {
    pub fn compare_draft(&mut self) {
        self.font_comparison = font_rendering::Comparison::Draft;
    }

    pub fn font_antialias(&self, window_id: Window, saved: Display) -> FontAntialias {
        let comparison_window = if self.popped { window() } else { Window::MAIN };
        if self.page == Page::FontRendering && window_id == comparison_window {
            self.font_comparison
                .choose(saved, self.draft.display)
                .font_antialias
        } else {
            self.draft.display.font_antialias
        }
    }

    fn show(
        &mut self,
        ui: &mut Ui<'_>,
        warning: Option<&str>,
        height: f32,
        popped: bool,
        saved_display: Display,
        context: PanelContext<'_>,
    ) -> Choice {
        let tr = crate::app::i18n::text(ui);
        ui.column().w_fill().h(height).gap(12).children(|ui| {
            let mut pages = vec![
                (
                    Page::General,
                    tr.preferences_page_general,
                    tr.preferences_page_general_tip,
                ),
                (
                    Page::Display,
                    tr.preferences_page_display,
                    tr.preferences_page_display_tip,
                ),
                (
                    Page::FontRendering,
                    tr.preferences_page_font_rendering,
                    tr.preferences_page_font_rendering_tip,
                ),
                (
                    Page::Chat,
                    tr.preferences_page_chat,
                    tr.preferences_page_chat_tip,
                ),
                (
                    Page::Notifications,
                    tr.preferences_page_notifications,
                    tr.preferences_page_notifications_tip,
                ),
                (
                    Page::Media,
                    tr.preferences_page_media,
                    tr.preferences_page_media_tip,
                ),
                (
                    Page::Storage,
                    tr.preferences_page_storage,
                    tr.preferences_page_storage_tip,
                ),
                (
                    Page::About,
                    tr.preferences_page_about,
                    tr.preferences_page_about_tip,
                ),
            ];
            if self.noticer.is_some() {
                pages.insert(
                    pages.len() - 1,
                    (Page::Noticer, "Noticer", "通知服务、账号授权与房间白名单"),
                );
            }
            let theme = ui.theme();
            // 等宽分段按最长标签估算最小宽度；窄窗换成多条，不压缩文字或点击区。
            let label_width = pages
                .iter()
                .map(|(_, label, _)| {
                    label
                        .chars()
                        .map(|c| {
                            if c == ' ' {
                                0.33
                            } else if c.is_ascii() {
                                0.60
                            } else {
                                1.0
                            }
                        })
                        .sum::<f32>()
                        * theme.font_size_sm
                })
                .fold(0.0, f32::max);
            let popout_width = if popped { 0.0 } else { 40.0 };
            let navigation_width = ui.available_width() - popout_width;
            let per_row = [pages.len(), pages.len().div_ceil(2), 3, 2]
                .into_iter()
                .find(|&count| navigation_width >= count as f32 * (label_width + 12.0))
                .unwrap_or(2);
            let previous = self.page;
            ui.row().w_fill().gap(6).items_start().children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    for row in pages.chunks(per_row) {
                        ui.segmented(&mut self.page)
                            .w_fill()
                            .small()
                            .aria_label(tr.preferences_title)
                            .children(|group| {
                                for &(page, label, tip) in row {
                                    group.item(page, label).aria_description(tip).tooltip(tip);
                                }
                            });
                    }
                });
                if !popped
                    && ui
                        .button(tr.preferences_popout)
                        .small()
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
            if self.page != previous {
                self.compare_draft();
            }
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
            let mut action = Choice::Keep;
            ui.key(("preferences-page", self.page as u8), |ui| {
                ui.scroll().fill().gap(9).children(|ui| match self.page {
                    Page::General => self.general(ui),
                    Page::Display => {
                        if !pinned {
                            self.preview(ui, None, true);
                        }
                        self.display(ui);
                    }
                    Page::FontRendering => self.font_rendering(ui, saved_display),
                    Page::Chat => self.chat(ui),
                    Page::Notifications => self.notifications(ui),
                    Page::Media => self.media(ui),
                    Page::Storage => self.storage(ui),
                    Page::Cache => {
                        self.cache_overview.open(ui);
                        if !self.cache_overview.show(ui) {
                            self.page = Page::Storage;
                        }
                    }
                    Page::Noticer => {
                        if let (Some(panel), Some(bridge)) = (&mut self.noticer, context.bridge) {
                            action = panel.show(ui, bridge, context.rooms);
                        }
                    }
                    Page::About => self.about(ui, context.updater),
                });
            });
            if action != Choice::Keep {
                return action;
            }
            if self.cache_overview.take_popout() {
                self.popped = true;
                ui.open_window(window(), options(ui));
            }
            if self.page == Page::Cache {
                return Choice::Keep;
            }
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if self.page != Page::Noticer
                    && ui
                        .button(tr.preferences_reset)
                        .ghost()
                        .tooltip(tr.preferences_reset_tip)
                        .clicked()
                {
                    self.draft = Settings::default();
                    self.editing_custom_image_filename = false;
                    self.compare_draft();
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
                    return Choice::Done;
                }
                Choice::Keep
            })
        })
    }

    fn preview(&mut self, ui: &mut Ui<'_>, height: Option<u32>, include_reply: bool) {
        let tr = crate::app::i18n::text(ui);
        let available = ui.available_width();
        if available >= 520.0 {
            let list_width = (available * 0.37).min(225.0);
            ui.row().w_fill().gap(8).children(|ui| {
                ui.column().w(list_width).children(|ui| {
                    self.preview_card(ui, height, PreviewPage::RoomList, include_reply);
                });
                ui.column().w_fill().children(|ui| {
                    self.preview_card(ui, height, PreviewPage::Messages, include_reply);
                });
            });
            return;
        }
        ui.flow().w_fill().gap(4).children(|ui| {
            for (page, label) in [
                (PreviewPage::Messages, tr.preferences_preview),
                (PreviewPage::RoomList, tr.preferences_room_list_preview),
            ] {
                let button = ui.button(label).small();
                if button
                    .when(self.preview_page == page, |button| button.primary())
                    .clicked()
                {
                    self.preview_page = page;
                }
            }
        });
        self.preview_card(ui, height, self.preview_page, include_reply);
    }

    fn preview_card(
        &self,
        ui: &mut Ui<'_>,
        height: Option<u32>,
        page: PreviewPage,
        include_reply: bool,
    ) {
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
                ui.row()
                    .w_fill()
                    .px(12)
                    .items_center()
                    .children(|ui| match page {
                        PreviewPage::Messages => {
                            ui.text(tr.preferences_preview).muted().text_sm();
                            ui.spacer();
                            ui.text(format!("{} px", Font::pixels(ui)))
                                .muted()
                                .text_sm();
                        }
                        PreviewPage::RoomList => {
                            ui.text(tr.preferences_room_list_preview).muted().text_sm();
                        }
                    });
                let example = |ui: &mut Ui<'_>| match page {
                    PreviewPage::Messages => crate::chat::history::preview(
                        ui,
                        self.draft.reading,
                        colors,
                        !self.draft.hide_avatars,
                        include_reply,
                    ),
                    PreviewPage::RoomList => crate::chat::shell::room_list_preview(
                        ui,
                        self.draft.display,
                        self.draft.reading,
                        self.draft.hide_previews,
                        &colors,
                    ),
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
        Self::toggle_with(ui, on, label, hint, |_| {});
    }

    /// 标签和常驻说明共用左栏，开关与可选的附加控件放在右边。
    fn toggle_with(
        ui: &mut Ui<'_>,
        on: &mut bool,
        label: &str,
        hint: Option<&str>,
        controls: impl FnOnce(&mut Ui<'_>),
    ) {
        let ((), row) = ui
            .row()
            .w_fill()
            .gap(10)
            .items_center()
            .children_with_response(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(label);
                    if let Some(hint) = hint {
                        ui.text(hint).w_fill().text_sm().muted();
                    }
                });
                controls(ui);
                let switch = ui.switch(on, "").aria_label(label);
                if let Some(hint) = hint {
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
}
