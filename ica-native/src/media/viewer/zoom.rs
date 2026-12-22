//! 图片查看器的缩放意图：自动适应与用户显式倍率始终可区分。

#[cfg(test)]
#[path = "tests/zoom.rs"]
mod tests;

/// 手动缩放通常可到原图的 20%；如果适配本身更小，下限随之降低。
pub const MIN_MANUAL_SCALE: f32 = 0.2;
/// 最高按原图像素的 20 倍（2000%）显示；仍为有限倍率，不改变解码大小。
pub const MAX_MANUAL_SCALE: f32 = 20.0;

/// 一帧内的缩放意图；只有显式回到适应才清除显式倍率。
#[derive(Debug, Clone, Copy)]
pub enum Request {
    Fit,
    Scale(f32),
}

/// 缩放请求与当前状态的差别：自动适应没有显式倍率，显式倍率也不会被折叠回自动。
#[derive(Debug, Default, Clone, Copy)]
pub struct Zoom {
    explicit: Option<f32>,
}

impl Zoom {
    /// 当前有效倍率；自动模式随窗口尺寸重新适配，显式模式保持用户选定的倍率。
    pub fn scale(self, fit: f32) -> f32 {
        self.explicit.unwrap_or(fit)
    }

    pub fn is_auto(self) -> bool {
        self.explicit.is_none()
    }

    /// 回到自动适应；这是唯一会清除显式倍率的入口。
    pub fn fit(&mut self) {
        self.explicit = None;
    }

    /// 应用一次显式缩放。低于窗口适配的倍率仍保存为显式值，之后窗口变化也不会被拉回适配。
    pub fn set(&mut self, target: f32, fit: f32) -> f32 {
        let current = self.scale(fit);
        // 放大窗口后，旧显式倍率可能低于新适配下限；点缩小不能反而放大图片。
        let lower = fit.min(MIN_MANUAL_SCALE).min(current);
        if target.is_nan() {
            return current;
        }
        let target = if target.is_finite() {
            target
        } else if target.is_sign_positive() {
            MAX_MANUAL_SCALE
        } else {
            lower
        };
        let next = target.clamp(lower, MAX_MANUAL_SCALE);
        self.explicit = Some(next);
        next
    }
}
