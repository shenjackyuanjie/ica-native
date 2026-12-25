//! CPUI 通用控件使用 Theme；聊天专用区域使用同一外观派生的色板。

use cpui::{BaseColor, Color, Theme};
use ica_config::cpui::{Display, ThemePalette};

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

/// 纯黑高对比深色配色：背景使用真正的黑色，表面只保留极小亮度差，
/// 适合希望减少屏幕发光面积、同时保持白字清晰可读的用户。
pub fn pitch_black_theme() -> Theme {
    Theme {
        background: Color::hex(0x000000),
        surface: Color::hex(0x080808),
        foreground: Color::hex(0xe6e6e6),
        muted: Color::hex(0x121212),
        muted_foreground: Color::hex(0x969696),
        border: Color::hex(0x202020),
        border_strong: Color::hex(0x373737),
        ..Theme::dark()
            .with_base_color(BaseColor::Neutral)
            .with_radius(9)
            .with_accent(Color::hex(0x8fa8e8))
    }
}

/// Winc 官方公开色板的独立颜色重实现；只迁移颜色意图，不复制 Winc 的 GPL 源码。
#[allow(clippy::too_many_arguments)]
fn winc_palette(
    dark: bool,
    background: u32,
    surface: u32,
    foreground: u32,
    muted: u32,
    muted_foreground: u32,
    border: u32,
    accent: u32,
) -> Theme {
    let base = if dark { Theme::dark() } else { Theme::light() };
    Theme {
        background: Color::hex(background),
        surface: Color::hex(surface),
        foreground: Color::hex(foreground),
        muted: Color::hex(muted),
        muted_foreground: Color::hex(muted_foreground),
        border: Color::hex(border),
        ..base
            .with_base_color(BaseColor::Slate)
            .with_radius(9)
            .with_accent(Color::hex(accent))
    }
}

pub fn winc_day_theme() -> Theme {
    winc_palette(
        false, 0xe9ebef, 0xfbfbfc, 0x24272e, 0xc9dcfa, 0x5c6370, 0xe1e4e8, 0x2b66d2,
    )
}

pub fn winc_paper_theme() -> Theme {
    winc_palette(
        false, 0xeae6de, 0xf7f4ee, 0x2a2824, 0xd6e0ee, 0x5f5a52, 0xe2ded5, 0x2a62c8,
    )
}

pub fn winc_night_theme() -> Theme {
    winc_palette(
        true, 0x15171c, 0x1b1e24, 0xd4d8df, 0x2c4468, 0x959ca8, 0x2c3038, 0x78aef2,
    )
}

pub fn winc_slate_theme() -> Theme {
    winc_palette(
        true, 0x1e2127, 0x252930, 0xced3db, 0x35496b, 0x99a0ac, 0x363b44, 0x7db2f2,
    )
}

pub struct ChatColors {
    pub rail: Color,
    pub sidebar: Color,
    pub selected: Color,
    pub received: Color,
    pub sent: Color,
    pub footer: Color,
    pub input: Color,
    /// 回复引用块的作者与正文；由 `for_display` 按当前外观与高对比度设置最终配色。
    pub reply_author: Color,
    pub reply_text: Color,
}

impl ChatColors {
    pub fn new(t: Theme, ica: bool) -> Self {
        let reply_author = t.foreground;
        let reply_text = if t.is_dark() {
            t.foreground.alpha(0.84)
        } else {
            t.muted_foreground
        };
        if ica && !t.is_dark() {
            return Self {
                rail: t.background,
                sidebar: t.surface,
                selected: t.muted,
                received: t.surface,
                sent: Color::hex(0xccf2cf),
                footer: t.background,
                input: t.surface,
                reply_author,
                reply_text,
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
                reply_author,
                reply_text,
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
            reply_author,
            reply_text,
        }
    }

    /// 对话与外观预览共用的色板：普通主题的回复引用取 Electron MessageReply 的
    /// 作者与正文颜色，高对比度保留主题派生的作者色与正文色以保证可读性。
    pub fn for_display(t: Theme, display: Display) -> Self {
        let dark = t.is_dark();
        let palette = display.palette(dark);
        let mut colors = Self::new(t, palette == ThemePalette::Ica);
        if !display.high_contrast {
            if palette == ThemePalette::PitchBlack {
                colors.rail = t.background;
                colors.sidebar = t.background;
            }
            colors.reply_author = Color::hex(if dark { 0xffffff } else { 0x0a0a0a });
            colors.reply_text = Color::hex(if dark { 0xd6d6d6 } else { 0x6e6e6e });
        }
        colors
    }
}
