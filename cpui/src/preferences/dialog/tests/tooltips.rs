use std::time::Duration;

use cpui_test::{Harness, Role, Setup};

use super::{app_with_config, cleanup, close_popped, isolated_dir, open_popped};
use crate::preferences::OptimizeMethod;

#[test]
fn inline_hints_stay_visible_and_history_mode_remains_editable() {
    let dir = isolated_dir("inline-hints");
    let mut h = Harness::with(Setup::new().size(920, 680), app_with_config(&dir));
    let pop = open_popped(&mut h);
    h.resize(380, 620);
    h.settle();

    // 不依赖悬停或鼠标：窄窗下说明在标签下面，开关仍可点按。
    let rail = "显示聊天分组栏";
    let explanation = h
        .get(Role::Switch, rail)
        .node
        .description()
        .unwrap()
        .to_owned();
    assert_ne!(explanation, rail);
    let hint = h.get(Role::Label, &explanation).rect();
    assert!(hint.y > h.get(Role::Label, rail).rect().y);
    assert!(hint.x + hint.w <= 380.0);
    h.hover(Role::Switch, rail);
    h.advance(Duration::from_secs(1));
    let count = |text: &str| {
        h.all(Role::Label)
            .iter()
            .filter(|l| l.name() == Some(text))
            .count()
    };
    assert_eq!(count(&explanation), 1, "悬停时不应再弹出同样的解释");
    h.click(Role::Switch, rail);
    assert!(
        h.app
            .chat
            .preferences
            .editor
            .as_ref()
            .unwrap()
            .draft
            .hide_rail
    );

    h.resize(600, 920);
    h.click(Role::RadioButton, "消息");
    h.settle();
    h.scroll_at((300.0, 450.0), 0.0, 8_000.0);
    h.settle();
    h.click(Role::RadioButton, "关闭（不推荐）");
    h.settle();
    h.get(Role::Label, "关闭自动加载更早消息，只显示已加载的消息");
    assert_eq!(
        h.app.chat.preferences.committed_reading().optimize_method,
        OptimizeMethod::Scroll
    );
    h.click(Role::Button, "应用");
    assert_eq!(
        h.app.chat.preferences.committed_reading().optimize_method,
        OptimizeMethod::None
    );
    close_popped(&mut h, pop);
    cleanup(&dir);
}
