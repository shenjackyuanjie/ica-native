use super::{MAX_MANUAL_SCALE, MIN_MANUAL_SCALE, Zoom};

#[test]
fn explicit_zoom_survives_fit_resizes_and_only_fit_returns_to_auto() {
    let fit = 0.525;
    let mut zoom = Zoom::default();
    assert!(zoom.is_auto());
    assert_eq!(zoom.scale(fit), fit);

    // 原始大小是显式 100%，即使它恰好等于当前 fit 也不能折叠成自动适配。
    let mut exact = Zoom::default();
    assert_eq!(exact.set(1.0, 1.0), 1.0);
    assert!(!exact.is_auto());
    assert_eq!(exact.scale(0.4), 1.0);

    // 比 fit 更小的缩小仍是显式倍率；窗口变化不会把它拉回 fit。
    assert_eq!(zoom.set(0.05, fit), MIN_MANUAL_SCALE);
    assert_eq!(zoom.scale(0.9), MIN_MANUAL_SCALE);
    assert_eq!(zoom.set(1.0, fit), 1.0);
    assert_eq!(zoom.scale(0.25), 1.0);

    // 大图的自动适配低于 20% 时，手动下限不低于 fit；上限始终是有限的 20 倍。
    assert_eq!(zoom.set(0.01, 0.1), 0.1);
    assert_eq!(zoom.set(0.08, 0.4), 0.1, "拉大窗后点缩小不能把图片放大");
    assert_eq!(zoom.set(100.0, fit), MAX_MANUAL_SCALE);
    assert_eq!(zoom.set(f32::INFINITY, fit), MAX_MANUAL_SCALE);

    zoom.fit();
    assert!(zoom.is_auto());
    assert_eq!(zoom.scale(0.9), 0.9);
}
