//! CPUI 通用控件使用 Theme；聊天专用区域使用同一外观派生的色板。

use cpui::{BaseColor, Color, Theme};

pub fn theme(dark: bool) -> Theme {
    let base = if dark { Theme::dark() } else { Theme::light() };
    let tone = |light, night| Color::hex(if dark { night } else { light });
    Theme {
        background: tone(0xf5f7fb, 0x151922),
        surface: tone(0xffffff, 0x202632),
        foreground: tone(0x1b2538, 0xe8edf6),
        muted: tone(0xeff2f8, 0x2c3445),
        muted_foreground: tone(0x657188, 0xa5b2c8),
        border: tone(0xe2e7f0, 0x323b4c),
        ..base
            .with_base_color(BaseColor::Slate)
            .with_radius(9)
            .with_accent(tone(0x4760d9, 0x97acff))
    }
}

/// 高对比度：在标准配色上直接拉开分隔与明暗，不换色相。
///
/// 相对标准配色的调整：
/// - 背景更远离表面（浅色压成浅灰蓝、深色压到近黑），层次一眼可见；
/// - border 加深到能当分隔线用，border_strong 再进一步，卡片与输入框轮廓成立；
/// - muted_foreground 往主前景靠（浅色 0x657188→0x2f3a4d，深色 0xa5b2c8→0xd7dfee）；
/// - muted 这个选中/强调底更实，accent 加深或提亮，强调色块上的文字对比足够。
pub fn high_contrast_theme(dark: bool) -> Theme {
    let tone = |light, night| Color::hex(if dark { night } else { light });
    Theme {
        background: tone(0xedf1f7, 0x080b10),
        surface: tone(0xffffff, 0x1b2230),
        foreground: tone(0x0b1220, 0xffffff),
        muted: tone(0xdfe5f0, 0x2a3345),
        muted_foreground: tone(0x2f3a4d, 0xd7dfee),
        border: tone(0x8e9bb3, 0x5b6a85),
        border_strong: tone(0x4a5568, 0x8fa0bd),
        ..theme(dark).with_accent(tone(0x1f31a8, 0xc2ceff))
    }
}

/// 取自 Icalingua++ 的 vac-mod/themes/index.js 中的深浅配色。
pub fn ica_theme(dark: bool) -> Theme {
    if !dark {
        return Theme {
            background: Color::hex(0xf8f9fa),
            surface: Color::hex(0xffffff),
            foreground: Color::hex(0x0a0a0a),
            muted: Color::hex(0xe5effa),
            muted_foreground: Color::hex(0x596269),
            border: Color::hex(0xe1e4e8),
            ..Theme::light()
                .with_base_color(BaseColor::Neutral)
                .with_radius(9)
                .with_accent(Color::hex(0x1976d2))
        };
    }
    Theme {
        background: Color::hex(0x131415),
        surface: Color::hex(0x181a1b),
        foreground: Color::hex(0xffffff),
        muted: Color::hex(0x292c30),
        muted_foreground: Color::hex(0xb3bac9),
        border: Color::hex(0x303335),
        border_strong: Color::hex(0x596269),
        ..Theme::dark()
            .with_base_color(BaseColor::Neutral)
            .with_radius(9)
            .with_accent(Color::hex(0x54d7eb))
    }
}

pub struct ChatColors {
    pub rail: Color,
    pub sidebar: Color,
    pub selected: Color,
    pub received: Color,
    pub sent: Color,
    pub footer: Color,
    pub input: Color,
}

impl ChatColors {
    pub fn new(t: Theme, ica: bool) -> Self {
        if ica && !t.is_dark() {
            return Self {
                rail: t.background,
                sidebar: t.surface,
                selected: t.muted,
                received: t.surface,
                sent: Color::hex(0xccf2cf),
                footer: t.background,
                input: t.surface,
            };
        }
        if ica {
            return Self {
                rail: Color::hex(0x000000),
                sidebar: Color::hex(0x0d0e0f),
                selected: Color::hex(0x22242a),
                received: Color::hex(0x22242a),
                sent: Color::hex(0x1f7e80),
                footer: t.background,
                input: Color::hex(0x202223),
            };
        }
        Self {
            rail: Color::hex(if t.is_dark() { 0x101318 } else { 0xeff3f8 }),
            sidebar: t.surface,
            selected: t.surface.mix(t.accent, 0.13),
            received: t.surface,
            sent: Color::hex(if t.is_dark() { 0x303e69 } else { 0xe1e8ff }),
            footer: t.surface,
            input: t.surface,
        }
    }
}
