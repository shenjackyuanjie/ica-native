//! 关系网配色与性能档位：从 CPUI 当前 `Theme` 派生，随明暗/高对比主题切换。

use super::model::Rgb8;
use cpui::{Color, Theme};

/// 关系网界面使用的配色集合。
#[derive(Clone, Copy)]
pub struct RelationTheme {
    pub page_bg: Color,
    pub surface: Color,
    pub surface_alt: Color,
    pub canvas: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub subtle: Color,
    pub button_fill: Color,
    pub button_border: Color,
    pub control_text: Color,
    pub grid: Color,
    pub edge: Color,
    pub edge_hover: Color,
    pub canvas_text: Color,
    pub canvas_hint: Color,
    pub overlay_fill: Color,
    pub overlay_border: Color,
    pub shadow: Color,
    pub success_fill: Color,
    pub success_text: Color,
    pub warning: Color,
    pub node_outline: Color,
}

impl RelationTheme {
    pub fn from_theme(theme: &Theme) -> Self {
        let dark = theme.is_dark();
        Self {
            page_bg: theme.background,
            surface: theme.surface,
            surface_alt: theme.muted,
            canvas: theme.background,
            border: theme.border,
            text: theme.foreground,
            muted: theme.muted_foreground,
            subtle: theme.muted_foreground.alpha(0.78),
            button_fill: theme.secondary,
            button_border: theme.border_strong,
            control_text: theme.secondary_foreground,
            grid: theme.border.alpha(0.38),
            edge: theme.muted_foreground,
            edge_hover: theme.foreground,
            canvas_text: theme.foreground,
            canvas_hint: theme.muted_foreground,
            overlay_fill: theme.surface,
            overlay_border: theme.border_strong,
            shadow: theme.shadow,
            success_fill: theme.success.alpha(0.32),
            success_text: theme.success,
            warning: theme.warning,
            node_outline: theme.foreground.alpha(if dark { 0.72 } else { 0.92 }),
        }
    }
}

/// 模型 RGB 转 CPUI 颜色。
pub fn rgb_color(rgb: Rgb8) -> Color {
    Color::hex((u32::from(rgb.r) << 16) | (u32::from(rgb.g) << 8) | u32::from(rgb.b))
}

/// 性能档位：按可见节点数分级，档位越高绘制越精简。
#[derive(Debug, Clone, Copy)]
pub struct RelationPerformanceLevel {
    pub index: usize,
    pub label: &'static str,
}

/// 按节点数量返回性能档位（流畅/良好/标准/性能/极速）。
pub fn relation_performance_level(node_count: usize) -> RelationPerformanceLevel {
    match node_count {
        0..=100 => RelationPerformanceLevel {
            index: 0,
            label: "流畅",
        },
        101..=500 => RelationPerformanceLevel {
            index: 1,
            label: "良好",
        },
        501..=2_000 => RelationPerformanceLevel {
            index: 2,
            label: "标准",
        },
        2_001..=10_000 => RelationPerformanceLevel {
            index: 3,
            label: "性能",
        },
        _ => RelationPerformanceLevel {
            index: 4,
            label: "极速",
        },
    }
}
