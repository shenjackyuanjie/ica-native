use std::time::Duration;

use cpui_test::{Harness, Role, Setup};

use crate::App;

use super::{app_with_config, cleanup, isolated_dir};

fn labels_named(h: &Harness<App>, text: &str) -> usize {
    h.all(Role::Label)
        .iter()
        .filter(|label| label.name() == Some(text))
        .count()
}

#[test]
fn preference_switches_only_show_tooltips_that_add_information() {
    let dir = isolated_dir("tooltips");
    let mut h = Harness::with(Setup::new().size(1200, 1000), app_with_config(&dir));
    h.click(Role::Button, "偏好设置");
    h.settle();

    // 最后发言人开关必须说明叠加位置与隐藏条件，而不是复读标签。
    let speaker = "在群头像上显示最后发言人";
    h.hover(Role::Switch, speaker);
    h.advance(Duration::from_secs(1));
    let speaker_tip =
        "在会话列表的群头像右下角叠加最后发言人的小头像；隐藏头像或会话预览时不显示。";
    assert!(
        h.find(Role::Label, speaker_tip).is_some(),
        "悬停最后发言人开关应显示它的实际行为"
    );
    h.leave();

    // 已经常驻在标签下的说明只关联给辅助技术，不再复制成第二个同名气泡。
    let preview = "隐藏会话预览";
    let preview_hint = "会话列表不显示消息和草稿正文。";
    assert_eq!(labels_named(&h, preview_hint), 1);
    assert_eq!(
        h.get(Role::Switch, preview).node.description(),
        Some(preview_hint),
        "常驻说明仍应作为开关的辅助技术说明"
    );
    h.hover(Role::Switch, preview);
    h.advance(Duration::from_secs(1));
    assert_eq!(
        labels_named(&h, preview_hint),
        1,
        "常驻说明不应在悬停时再重复弹出"
    );
    h.leave();

    // 离线时头像开关没有补充信息；意义自明的标签不应退回用标签本身充当提示。
    let avatars = "加载可见头像";
    assert_eq!(labels_named(&h, avatars), 1);
    h.hover(Role::Switch, avatars);
    h.advance(Duration::from_secs(1));
    assert_eq!(
        labels_named(&h, avatars),
        1,
        "没有补充信息的开关不应弹出复读标签的气泡"
    );
    cleanup(&dir);
}
