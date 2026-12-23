use cpui::Key;
use cpui_test::{Harness, Role, Setup};

use super::{app_with_config, cleanup, close_popped, isolated_dir, open_popped, saved};

#[test]
fn changing_chat_image_limit_only_takes_effect_after_apply() {
    let dir = isolated_dir("image-limit");
    let mut h = Harness::with(Setup::new().size(1000, 1500), app_with_config(&dir));
    let pop = open_popped(&mut h);
    h.click(Role::RadioButton, "存储");
    h.settle();
    let label = "单张聊天图片下载上限";
    assert_eq!(h.get(Role::SpinButton, label).node.value(), Some("32"));
    h.click(Role::SpinButton, label);
    h.key(Key::Up);
    assert_eq!(h.get(Role::SpinButton, label).node.value(), Some("33"));
    assert_eq!(
        h.app
            .chat
            .preferences
            .committed_reading()
            .chat_image_limit_bytes(),
        32 << 20
    );
    assert!(saved(&dir).cpui.demo.is_none());

    h.click(Role::Button, "应用");
    assert_eq!(
        h.app
            .chat
            .preferences
            .committed_reading()
            .chat_image_limit_bytes(),
        33 << 20
    );
    assert_eq!(
        saved(&dir).cpui.demo.unwrap().reading.chat_image_limit_mib,
        33
    );
    close_popped(&mut h, pop);
    cleanup(&dir);
}

#[test]
fn apply_persists_and_keeps_editing_while_cancel_only_drops_unapplied_changes() {
    let dir = isolated_dir("apply-modal");
    let mut h = Harness::with(Setup::new().size(920, 680), app_with_config(&dir));
    h.click(Role::Button, "偏好设置");
    h.settle();
    h.click(Role::RadioButton, "媒体");
    h.click(Role::Switch, "隐藏聊天图片");
    h.click(Role::Switch, "允许同时打开多个看图窗口");
    assert!(!h.app.chat.preferences.hide_images, "未应用前只保留草稿");
    assert!(
        h.app
            .chat
            .preferences
            .committed_reading()
            .allow_multiple_image_windows
    );
    assert!(saved(&dir).cpui.demo.is_none());

    h.click(Role::Button, "应用");
    h.settle();
    assert!(h.app.chat.preferences.hide_images, "应用立即作用于运行态");
    assert!(h.app.chat.preferences.editor.is_some(), "应用后仍保持编辑");
    h.get(Role::Button, "应用");
    let stored = saved(&dir);
    let demo = stored.cpui.demo.as_ref().expect("应用后写入配置");
    assert!(demo.hide_images);
    assert!(!demo.reading.allow_multiple_image_windows);
    assert!(
        !h.app
            .chat
            .preferences
            .committed_reading()
            .allow_multiple_image_windows
    );
    assert!(!demo.hide_previews);

    h.click(Role::RadioButton, "常用");
    h.click(Role::Switch, "隐藏会话预览");
    h.click(Role::Button, "取消");
    h.settle();
    assert!(h.find(Role::Button, "应用").is_none());
    assert!(h.app.chat.preferences.editor.is_none());
    assert!(h.app.chat.preferences.hide_images, "取消不回滚已应用项");
    assert!(!h.app.chat.preferences.hide_previews, "取消丢弃未应用修改");
    let demo = saved(&dir).cpui.demo.expect("已保存的配置仍在");
    assert!(demo.hide_images);
    assert!(!demo.hide_previews);

    h.click(Role::Button, "偏好设置");
    h.settle();
    h.click(Role::Switch, "隐藏会话预览");
    h.click(Role::Button, "完成");
    assert!(h.app.chat.preferences.editor.is_none());
    assert!(h.find(Role::Button, "完成").is_none());
    assert!(h.app.chat.preferences.hide_images);
    assert!(h.app.chat.preferences.hide_previews);
    let demo = saved(&dir).cpui.demo.expect("完成再次保存");
    assert!(demo.hide_images && demo.hide_previews);
    cleanup(&dir);
}

#[test]
fn clicking_outside_preferences_protects_unapplied_changes() {
    let dir = isolated_dir("confirm-modal-close");
    let mut h = Harness::with(Setup::new().size(1000, 900), app_with_config(&dir));
    let outside = (32.0, 450.0);
    let confirmation = "要保存偏好设置的修改吗？";
    let open = |h: &mut Harness<crate::App>| {
        h.click(Role::Button, "偏好设置");
        h.settle();
    };

    // 改回原值并不算未保存；普通遮罩点击不再多弹一层。
    open(&mut h);
    h.click(Role::Switch, "隐藏会话预览");
    h.click(Role::Switch, "隐藏会话预览");
    h.click_at(outside);
    h.settle();
    assert!(h.app.chat.preferences.editor.is_none());
    assert!(h.find(Role::Dialog, confirmation).is_none());

    open(&mut h);
    h.click(Role::Switch, "隐藏会话预览");
    h.click(Role::Button, "应用");
    h.click(Role::RadioButton, "媒体");
    h.click(Role::Switch, "隐藏聊天图片");
    h.click_at(outside);
    h.settle();
    h.get(Role::Dialog, confirmation);
    assert!(!h.app.chat.preferences.hide_images, "确认前不应用草稿");
    h.key(Key::Escape);
    h.settle();
    assert!(h.find(Role::Dialog, confirmation).is_none());
    h.get(Role::Switch, "隐藏聊天图片");
    assert!(
        h.app
            .chat
            .preferences
            .editor
            .as_ref()
            .unwrap()
            .draft
            .hide_images
    );

    // 换一个遮罩位置，模拟另一次点击而不是延续上次的双击。
    h.click_at((48.0, 475.0));
    h.settle();
    h.click(Role::Button, "继续编辑");
    h.settle();
    assert!(h.find(Role::Dialog, confirmation).is_none());
    assert!(
        h.app
            .chat
            .preferences
            .editor
            .as_ref()
            .unwrap()
            .draft
            .hide_images
    );

    h.click_at(outside);
    h.settle();
    h.click(Role::Button, "不保存");
    h.settle();
    assert!(h.app.chat.preferences.editor.is_none());
    let committed = saved(&dir).cpui.demo.unwrap();
    assert!(committed.hide_previews && !committed.hide_images);

    open(&mut h);
    h.click(Role::RadioButton, "媒体");
    h.click(Role::Switch, "隐藏聊天图片");
    h.click_at(outside);
    h.settle();
    h.click(Role::Button, "保存并关闭");
    h.settle();
    assert!(h.app.chat.preferences.editor.is_none());
    assert!(h.app.chat.preferences.hide_images);
    let committed = saved(&dir).cpui.demo.unwrap();
    assert!(committed.hide_previews && committed.hide_images);
    cleanup(&dir);
}

#[test]
fn popped_window_apply_stays_open_and_escape_or_titlebar_only_drops_unapplied_changes() {
    for close in ["Esc", "标题栏"] {
        let dir = isolated_dir(&format!("apply-popped-{close}"));
        let mut h = Harness::with(Setup::new().size(920, 1000), app_with_config(&dir));
        let pop = open_popped(&mut h);
        h.click(Role::RadioButton, "媒体");
        h.click(Role::Switch, "隐藏聊天图片");
        let applied = h.click(Role::Button, "应用");
        assert!(!applied.close_window, "应用不关闭独立窗口");
        h.settle();
        assert!(h.app.chat.preferences.editor.is_some());
        h.get(Role::Button, "应用");
        assert!(h.app.chat.preferences.hide_images);
        assert!(
            saved(&dir)
                .cpui
                .demo
                .as_ref()
                .is_some_and(|s| s.hide_images)
        );

        h.click(Role::RadioButton, "常用");
        h.click(Role::Switch, "隐藏会话预览");
        match close {
            "Esc" => assert!(h.key(Key::Escape).close_window),
            _ => assert!(cpui::App::close_requested(&mut h.app, pop)),
        }
        close_popped(&mut h, pop);
        assert!(h.app.chat.preferences.editor.is_none());
        assert!(h.app.chat.preferences.hide_images, "关闭仍保留已应用项");
        assert!(!h.app.chat.preferences.hide_previews, "关闭丢弃未应用修改");
        let demo = saved(&dir).cpui.demo.expect("已保存的配置仍在");
        assert!(demo.hide_images);
        assert!(!demo.hide_previews);

        // 再次打开后点完成仍会应用并关闭独立窗口。
        let pop = open_popped(&mut h);
        h.click(Role::Switch, "隐藏会话预览");
        let done = h.click(Role::Button, "完成");
        assert!(done.close_window, "完成关闭独立窗口");
        close_popped(&mut h, pop);
        assert!(h.app.chat.preferences.editor.is_none());
        assert!(h.app.chat.preferences.hide_images && h.app.chat.preferences.hide_previews);
        let demo = saved(&dir).cpui.demo.expect("完成再次保存");
        assert!(demo.hide_images && demo.hide_previews);
        cleanup(&dir);
    }
}
