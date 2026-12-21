//! 外观页：主题配色、头像、字号密度与消息预览。

use crate::chat::shell::AvatarShape;
use crate::preferences::dialog::Editor;
use crate::preferences::{Density, Display, Font, FontUi, RoomListDensity};
use cpui::{Align, IconName, Ui};

impl Editor {
    fn theme(ui: &mut Ui<'_>, d: &mut Display) {
        let tr = crate::app::i18n::text(ui);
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
        let contrast = tr.preferences_high_contrast;
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(tr.preferences_theme).font_medium();
            ui.spacer();
            ui.text(if d.high_contrast {
                contrast
            } else if d.ica(dark) {
                ica
            } else {
                standard
            })
            .text_sm()
            .muted();
        });
        ui.row().w_fill().children(|ui| {
            let width = ui.available_width();
            let modes = [
                (None, tr.preferences_theme_system),
                (Some(true), tr.preferences_theme_dark),
                (Some(false), tr.preferences_theme_light),
            ];
            let previous = d.dark;
            let mut segments = None;
            ui.segmented(&mut d.dark)
                .w_fill()
                .aria_label(tr.preferences_theme)
                .children(|g| {
                    segments = Some(modes.map(|(mode, label)| {
                        g.item(mode, label)
                            .aria_description(tr.preferences_theme_tip)
                            .response()
                    }));
                });
            // 配色按钮独立于分段选择。系统项沿用当前生效的明暗，不写死模式。
            for (index, ((mode, _), segment)) in modes
                .into_iter()
                .zip(segments.expect("已声明三个主题分段"))
                .enumerate()
            {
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
                                .tooltip(format!("{} · {}", name, tr.preferences_palette_tip))
                                .response()
                        });
                    // 两个点击区共用一个配色菜单；切换入口时旧浮层不再声明。
                    let use_segment = ui.local_mut(
                        "segment-trigger",
                        || false,
                        |active| {
                            if trigger.pressed() || trigger.clicked() {
                                *active = false;
                            } else if previous == mode && (segment.pressed() || segment.clicked()) {
                                *active = true;
                            } else if previous != mode {
                                *active = false;
                            }
                            *active
                        },
                    );
                    let anchor = if use_segment { &segment } else { &trigger };
                    ui.dropdown_menu(anchor).align(Align::End).children(|ui| {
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

    pub fn display(&mut self, ui: &mut Ui<'_>) {
        let tr = crate::app::i18n::text(ui);
        let connected = self.connected;
        let draft = &mut self.draft;
        let d = &mut draft.display;
        let r = &mut draft.reading;
        Self::theme(ui, d);
        ui.text(tr.preferences_theme_tip).w_fill().text_sm().muted();
        let border = ui.theme().border;
        ui.row().w_fill().h(1).bg(border);
        let narrow = ui.available_width() < 24.0 * ui.theme().font_size;
        let mut px = Font::pixels(ui);
        ui.text(tr.preferences_reading).font_semibold();
        let mut system = d.font == Font::System;
        let was_system = system;
        Self::toggle_with(
            ui,
            &mut system,
            tr.preferences_system,
            Some(tr.preferences_system_font_tip),
            |ui| {
                if !narrow {
                    Self::font_input(ui, &mut d.font, px);
                }
            },
        );
        if system != was_system {
            d.font = if system {
                Font::System
            } else {
                Font::Pixels(px)
            };
        }
        if narrow {
            Self::font_input(ui, &mut d.font, px);
        }
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.text(Font::MIN.to_string()).muted().text_sm();
            if ui
                .slider(&mut px, Font::MIN..=Font::MAX)
                .w_fill()
                .step(1)
                .aria_label(tr.preferences_font)
                .aria_description(tr.preferences_font_hint)
                .changed()
            {
                d.font = Font::Pixels(px);
            }
            ui.text(Font::MAX.to_string()).muted().text_sm();
        });
        ui.text(tr.preferences_font_hint).w_fill().text_sm().muted();
        ui.row().w_fill().h(1).bg(border);
        ui.text(tr.preferences_density).font_semibold();
        let old_density = r.density;
        let old_list_density = r.room_list_density();
        let choices = [
            (Density::Comfortable, tr.preferences_density_comfortable),
            (Density::Compact, tr.preferences_density_compact),
            (Density::Plain, tr.preferences_density_plain),
            (Density::Qq2008, "QQ 2008"),
        ];
        if narrow {
            ui.select(&mut r.density, &choices)
                .w_fill()
                .aria_label(tr.preferences_density)
                .aria_description(tr.preferences_density_tip);
        } else {
            ui.segmented(&mut r.density)
                .w_fill()
                .aria_label(tr.preferences_density)
                .children(|g| {
                    for (density, name) in choices {
                        g.item(density, name)
                            .aria_description(tr.preferences_density_tip);
                    }
                });
        }
        ui.text(tr.preferences_density_tip)
            .w_fill()
            .text_sm()
            .muted();
        // 旧配置缺列表密度时，首次调整消息排版前先固化旧列表观感。
        if r.density != old_density {
            r.room_list_density.get_or_insert(old_list_density);
        }
        ui.text(tr.preferences_room_list_density).font_semibold();
        let mut list_density = r.room_list_density();
        let choices = [
            (
                RoomListDensity::Comfortable,
                tr.preferences_room_list_comfortable,
            ),
            (RoomListDensity::Compact, tr.preferences_room_list_compact),
        ];
        if narrow {
            ui.select(&mut list_density, &choices)
                .w_fill()
                .aria_label(tr.preferences_room_list_density)
                .aria_description(tr.preferences_room_list_density_tip);
        } else {
            ui.segmented(&mut list_density)
                .w_fill()
                .aria_label(tr.preferences_room_list_density)
                .children(|g| {
                    for (density, name) in choices {
                        g.item(density, name);
                    }
                });
        }
        if list_density != old_list_density {
            r.room_list_density = Some(list_density);
        }
        ui.text(tr.preferences_room_list_density_tip)
            .w_fill()
            .text_sm()
            .muted();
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
                .aria_label(tr.preferences_gap)
                .aria_description(tr.preferences_gap_tip);
        });
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text("0").text_sm().muted();
            ui.slider(&mut r.extra_gap, 0..=24)
                .step(1)
                .w_fill()
                .aria_label(tr.preferences_gap)
                .aria_description(tr.preferences_gap_tip);
            ui.text("24").text_sm().muted();
        });
        ui.text(tr.preferences_gap_tip).w_fill().text_sm().muted();
        Self::toggle(
            ui,
            &mut d.reduce_motion,
            tr.preferences_reduce_motion,
            Some(tr.preferences_reduce_motion_tip),
        );
        // 高对比度与深浅正交：勾上后仍按当前明暗取对应的高对比配色。
        // 与减少动效一起放在阅读设置末尾。
        Self::toggle(
            ui,
            &mut d.high_contrast,
            tr.preferences_high_contrast,
            Some(tr.preferences_high_contrast_tip),
        );
        ui.row().w_fill().h(1).bg(border);
        // 头像属于外观：从常用页归入此处，按加载、形状、群头像发言标记集中排列；
        // 放在主题与阅读设置之后，原有外观控件的位置保持不变。
        let mut avatars = !draft.hide_avatars;
        Self::toggle_with(
            ui,
            &mut avatars,
            tr.preferences_avatars,
            connected.then_some(tr.preferences_avatars_hint),
            |ui| {
                ui.select(
                    &mut r.avatar_shape,
                    &[
                        (AvatarShape::Circle, tr.preferences_avatar_circle),
                        (AvatarShape::Rounded, tr.preferences_avatar_rounded),
                    ],
                )
                .w(144)
                .aria_label(tr.preferences_avatar_shape)
                .aria_description(tr.preferences_avatar_shape_tip);
            },
        );
        ui.text(tr.preferences_avatar_shape_tip)
            .w_fill()
            .text_sm()
            .muted();
        draft.hide_avatars = !avatars;
        let mut speaker = !r.hide_speaker_avatar;
        Self::toggle(
            ui,
            &mut speaker,
            tr.preferences_speaker,
            Some(tr.preferences_speaker_tip),
        );
        r.hide_speaker_avatar = !speaker;
    }
}
