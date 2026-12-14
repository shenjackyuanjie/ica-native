use cpui::accesskit::Toggled;
use cpui_test::{Harness, Role, Setup};

use super::{app_with_config, cleanup, isolated_dir, open_popped};

fn assert_label_left_of_switch(h: &Harness<crate::App>, label: &str) {
    let text = h.get(Role::Label, label).rect();
    let switch = h.get(Role::Switch, label).rect();
    assert!(
        switch.x > text.x + 10.0,
        "{label}: 标签 {text:?} 应在开关 {switch:?} 左侧"
    );
}

/// 所有偏好页的开关都用同一结构：标签/说明在左，轨道靠右；带下拉或数字框的行右侧控件顺序稳定。
#[test]
fn preference_switches_keep_labels_left_and_tracks_right_with_accessible_names() {
    let dir = isolated_dir("switch-layout");
    let mut h = Harness::with(Setup::new().size(920, 1400), app_with_config(&dir));
    open_popped(&mut h);

    for label in [
        "显示聊天分组栏",
        "显示分组未读徽标",
        "隐藏会话预览",
        "隐藏聊天图片",
        "加载可见头像",
        "在群头像上显示最后发言人",
    ] {
        assert_label_left_of_switch(&h, label);
    }
    let avatars = h.get(Role::Switch, "加载可见头像").rect();
    let shape = h.get(Role::ComboBox, "头像形状").rect();
    assert!(avatars.x > shape.x, "头像形状下拉保持右侧、开关更靠右");
    let badge = h.get(Role::Switch, "显示分组未读徽标");
    assert_eq!(badge.node.toggled(), Some(Toggled::True));
    h.click(Role::Switch, "隐藏聊天图片");
    assert_eq!(
        h.get(Role::Switch, "隐藏聊天图片").node.toggled(),
        Some(Toggled::True)
    );

    h.click(Role::RadioButton, "外观");
    h.settle();
    for label in [
        "跟随系统",
        "合并连续消息",
        "紧凑、纯文本和 QQ 2008 显示小头像",
    ] {
        assert_label_left_of_switch(&h, label);
    }
    let system = h.get(Role::Switch, "跟随系统").rect();
    let font = h.get(Role::SpinButton, "字号").rect();
    assert!(system.x > font.x, "字号输入保持右侧、系统开关更靠右");
    h.click(Role::Switch, "跟随系统");
    h.get(Role::Switch, "跟随系统");

    h.click(Role::RadioButton, "消息");
    h.settle();
    for label in [
        "高亮可点击的网页链接",
        "中英文、数字间自动加空格",
        "手动发送时中英文间补空格",
        "发送文件时自动识别类型",
        "自动加载可见的聊天图片",
        "聊天图片优先加载缩略图",
        "静默获取历史消息",
        "视频直接在系统播放器打开",
    ] {
        assert_label_left_of_switch(&h, label);
    }
    cleanup(&dir);
}
