use std::time::Duration;

use cpui::{App, Rect, Ui};
use cpui_test::{Harness, Role, Setup};

struct Input {
    text: String,
    caret: Option<Rect>,
    blur: bool,
}

impl App for Input {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if std::mem::take(&mut self.blur) {
            ui.clear_focus();
        }
        let input = ui.text_input(&mut self.text).autofocus().response();
        self.caret = ui
            .text_selection(&input)
            .map(|selection| selection.caret_rect);
    }
}

fn differs_near(a: &[u32], b: &[u32], width: usize, caret: Rect) -> bool {
    let x0 = (caret.x.floor() as isize - 3).max(0) as usize;
    let y0 = (caret.y.floor() as isize - 3).max(0) as usize;
    let x1 = ((caret.x + caret.w).ceil() as usize + 3).min(width);
    let y1 = (caret.y + caret.h).ceil() as usize + 3;
    for y in y0..y1 {
        for x in x0..x1 {
            let index = y * width + x;
            if a[index] != b[index] {
                return true;
            }
        }
    }
    false
}

fn same_snapshot(h: &Harness<Input>) -> Vec<u32> {
    h.snapshot().pixels.clone()
}

/// 聚焦文本输入的光标按半周期闪烁：只在边界定时唤醒、隐藏半个周期后重新出现，静止时不空转。
#[test]
fn focused_input_caret_blinks_on_boundaries_without_continuous_repaint() {
    let mut h = Harness::with(
        Setup::new().size(220, 80).motion(false),
        Input {
            text: String::new(),
            caret: None,
            blur: false,
        },
    );
    let start = h.now();
    let caret = h.app.caret.expect("聚焦输入框报告光标位置");
    let visible = same_snapshot(&h);
    let first = h.output().wake.expect("光标应安排下一次边界重绘");
    assert!(!h.output().repaint, "静止闪烁不应请求连续重绘");
    assert!(first > start);
    let half = first - start;
    assert!(
        half >= Duration::from_millis(300) && half <= Duration::from_millis(700),
        "标准半周期节拍，实际 {half:?}"
    );

    // 边界前出现无关帧：光标仍亮，唤醒时间不被推后，也不请求立即重绘。
    h.advance(half / 2);
    assert_eq!(h.output().wake, Some(first));
    assert!(!h.output().repaint);
    let before = same_snapshot(&h);
    assert!(!differs_near(
        &visible,
        &before,
        h.snapshot().width as usize,
        caret
    ));

    // 到达边界：光标隐藏，并只为下一个半周期边界安排唤醒。
    h.advance(first - h.now());
    assert_eq!(h.now(), first);
    assert!(!h.output().repaint);
    let hidden = same_snapshot(&h);
    assert!(
        differs_near(&visible, &hidden, h.snapshot().width as usize, caret),
        "半周期边界后光标应隐藏"
    );
    let second = h.output().wake.expect("隐藏期仍需安排下一次点亮");
    assert_eq!(second, first + half, "只在下一个半周期边界唤醒");

    // 再过一个半周期：光标重新可见，节奏保持。
    h.advance(second - h.now());
    assert!(!h.output().repaint);
    let shown = same_snapshot(&h);
    assert!(
        differs_near(&hidden, &shown, h.snapshot().width as usize, caret),
        "下一个边界后光标重新显示"
    );
    assert_eq!(h.output().wake, Some(second + half));

    // 失焦后不画光标，也不再为闪烁定时唤醒。
    h.advance(half);
    let hidden = same_snapshot(&h);
    h.app.blur = true;
    h.frame();
    assert_eq!(h.output().wake, None);
    assert!(!h.output().repaint);
    let blurred = same_snapshot(&h);
    assert!(
        !differs_near(&blurred, &hidden, h.snapshot().width as usize, caret),
        "失焦后光标区域与隐藏态一致"
    );

    // 点击重新聚焦立即点亮，并按新的起点继续闪烁。
    let clicked = h.now();
    let center = h.only(Role::TextInput).center();
    h.click_at(center);
    let caret = h.app.caret.expect("重新聚焦后仍有光标");
    let relit = h.output().wake.expect("点击后重新计时");
    assert!(relit > clicked && relit <= clicked + half + Duration::from_millis(1));
    assert!(!h.output().repaint);
    let lit = same_snapshot(&h);
    h.advance(relit - h.now());
    let dark = same_snapshot(&h);
    assert!(
        differs_near(&lit, &dark, h.snapshot().width as usize, caret),
        "点击重置为亮后到下一个边界才隐藏"
    );
}

/// 输入、移动光标和 IME 组合都会把闪烁重置为亮，并从事件时刻重新计时。
#[test]
fn typing_moving_and_composing_reset_the_caret_to_visible() {
    let mut h = Harness::with(
        Setup::new().size(220, 80).motion(false),
        Input {
            text: "ab".into(),
            caret: None,
            blur: false,
        },
    );
    let start = h.now();
    let half = h.output().wake.unwrap() - start;
    // 进入隐藏期。
    h.advance(half);
    let hidden = same_snapshot(&h);

    // 输入字符：立即点亮并重新计时。
    let typed_at = h.now();
    h.type_text("c");
    let caret = h.app.caret.unwrap();
    assert_eq!(h.output().wake, Some(typed_at + half));
    assert!(!h.output().repaint);
    let lit = same_snapshot(&h);
    assert_ne!(lit, hidden);
    h.advance(half);
    let dark = same_snapshot(&h);
    assert!(
        differs_near(&lit, &dark, h.snapshot().width as usize, caret),
        "输入后应重新经历亮到灭"
    );

    // 移动光标：隐藏期按键时重置为亮。
    let moved_at = h.now();
    h.key(cpui::Key::Left);
    let caret = h.app.caret.unwrap();
    assert_eq!(h.output().wake, Some(moved_at + half));
    let moved = same_snapshot(&h);
    h.advance(half);
    let dark = same_snapshot(&h);
    assert!(differs_near(
        &moved,
        &dark,
        h.snapshot().width as usize,
        caret
    ));

    // IME 组合变化：隐藏期开始预编辑同样重置为亮。
    let composed_at = h.now();
    h.compose("ni");
    let caret = h.app.caret.unwrap();
    assert_eq!(h.output().wake, Some(composed_at + half));
    let composed = same_snapshot(&h);
    h.advance(half);
    let dark = same_snapshot(&h);
    assert!(differs_near(
        &composed,
        &dark,
        h.snapshot().width as usize,
        caret
    ));
}
