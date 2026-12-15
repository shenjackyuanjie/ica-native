use super::*;
use crate::appearance::MessageSendKey;
use crate::{IcaBridge, IcaCfg};

#[allow(clippy::field_reassign_with_default)]
fn legacy_config() -> IcaCfg {
    let mut cfg = IcaCfg::default();
    cfg.lang = Some("ja-JP".into());
    cfg.bridges.push(IcaBridge {
        name: "主账号".into(),
        url: "wss://example.invalid/socket".into(),
        private_key: "00".repeat(32),
        enable: true,
        allow_protocol_mismatch: false,
        noticer: Default::default(),
    });
    let screen = cfg.screen.get_or_insert_with(Default::default);
    screen.width = 1280.0;
    screen.centered = true;
    cfg.custom_chat.key_to_send_message = MessageSendKey::ShiftEnter;
    cfg.custom_chat.hide_chat_img = true;
    cfg.custom_chat.hide_chat_video = true;
    cfg.custom_chat.disable_super_face = true;
    cfg.custom_chat.disable_img_swap_in_chat = true;
    cfg.custom_chat.disable_chat_group = true;
    cfg.custom_chat.disable_chat_group_dot = true;
    cfg.custom_chat.disable_highlight_url = true;
    cfg.custom_chat.sort_stickers_by_time = false;
    cfg.custom_chat.disable_image_viewer_touch_gestures = true;
    cfg.custom_chat.use_pangu_to_view_msg = true;
    cfg.custom_chat.use_pangu_to_send_msg = true;
    cfg.custom_chat.auto_read_on_select = false;
    cfg.custom_chat.high_contrast_chat = true;
    // 没有明确映射或存在语义反转风险的字段。
    cfg.custom_chat.use_local_image_viewer = true;
    cfg.custom_chat.disable_adaptive_single_panel_mode = false;
    cfg.custom_chat.remove_emoji_in_group_name = true;
    cfg.custom_chat.disable_file_type_selection = true;
    cfg.custom_chat.enable_topic_button = false;
    cfg.custom_chat.hide_group_member_avatar = true;
    cfg.custom_chat.show_message_avatar = false;
    cfg.ui_setting.clear_search_on_room_select = false;
    cfg.ui_setting.auto_fetch_history_on_room_select = true;
    cfg.ui_setting.scroll_to_bottom_after_send = false;
    cfg.ui_setting.reedit_draft_conflict_mode = crate::ReEditDraftConflictMode::SkipIfNonEmpty;
    cfg.ui_setting.relation_network.max_labels = 42;
    cfg.sticker_path = Some("stickers".into());
    cfg.cache_path = Some("cache".into());
    cfg.image_cache_max_bytes = 7;
    cfg.tokio_rt_work_thread = 9;
    cfg.noticer.enabled = true;
    cfg.noticer.port = 12345;
    cfg.bridges[0].noticer.token = "legacy-noticer-token".into();
    cfg
}

#[test]
fn legacy_mapping_uses_only_explicit_fields_and_syncs_back_known_fields() {
    let mut cfg = legacy_config();
    let mapped = settings_from_legacy(&cfg);
    assert_eq!(mapped.send_key, SendKey::ShiftEnter);
    assert!(mapped.hide_images);
    assert!(mapped.hide_rail && mapped.hide_badges);
    assert!(mapped.display.high_contrast);
    assert!(mapped.reading.hide_videos);
    assert!(mapped.reading.disable_super_face);
    assert!(mapped.reading.single_image);
    assert!(mapped.reading.disable_links);
    assert!(mapped.reading.disable_gestures);
    assert!(mapped.reading.pangu_spacing && mapped.reading.pangu_send);
    assert!(!mapped.reading.select_marks_read);
    assert_eq!(mapped.reading.sticker_sort, StickerSort::Default);
    assert!(mapped.reading.fetch_history_on_open);
    // 旧顶层 lang 留给 follow-config；未映射的旧字段不进入 CPUI 偏好。
    assert_eq!(mapped.lang, Language::Config);
    assert_eq!(mapped.reading.density, Density::Comfortable);
    assert!(!mapped.hide_previews);
    assert_eq!(mapped.relation_network.max_labels, 42);

    // 保存 CPUI 的新值：映射字段同步回旧顶层，未映射字段与其它段保持原样。
    let mut changed = mapped.clone();
    changed.send_key = SendKey::CtrlEnter;
    changed.hide_images = false;
    changed.hide_rail = false;
    changed.reading.sticker_sort = StickerSort::Oldest;
    changed.reading.select_marks_read = true;
    changed.reading.fetch_history_on_open = false;
    changed.reading.disable_links = false;
    changed.display.high_contrast = false;
    changed.relation_network.max_labels = 77;
    sync_legacy_fields(&mut cfg, &changed);

    assert_eq!(
        cfg.custom_chat.key_to_send_message,
        MessageSendKey::CtrlEnter
    );
    assert!(!cfg.custom_chat.hide_chat_img);
    assert!(!cfg.custom_chat.disable_chat_group && !cfg.custom_chat.hide_chat_group_sidebar);
    assert!(!cfg.custom_chat.sort_stickers_by_time);
    assert!(cfg.custom_chat.auto_read_on_select);
    assert!(!cfg.custom_chat.disable_highlight_url);
    assert!(!cfg.custom_chat.high_contrast_chat);
    assert!(!cfg.ui_setting.auto_fetch_history_on_room_select);
    assert!(cfg.custom_chat.use_local_image_viewer);
    assert!(cfg.custom_chat.hide_group_member_avatar && !cfg.custom_chat.show_message_avatar);
    assert!(!cfg.ui_setting.clear_search_on_room_select);
    assert_eq!(
        cfg.ui_setting.reedit_draft_conflict_mode,
        crate::ReEditDraftConflictMode::SkipIfNonEmpty
    );
    assert_eq!(cfg.ui_setting.relation_network.max_labels, 77);
    assert_eq!(cfg.sticker_path.as_deref(), Some("stickers"));
    assert_eq!(cfg.cache_path.as_deref(), Some("cache"));
    assert_eq!(cfg.image_cache_max_bytes, 7);
    assert_eq!(cfg.tokio_rt_work_thread, 9);
    assert_eq!(cfg.screen.as_ref().map(|screen| screen.width), Some(1280.0));
    assert!(cfg.noticer.enabled);
    assert_eq!(cfg.noticer.port, 12345);
    assert_eq!(cfg.bridges[0].noticer.token, "legacy-noticer-token");
    assert_eq!(cfg.lang.as_deref(), Some("ja-JP"));

    // 只有显式写出的旧字段才算用户偏好，serde 默认值不进入 CPUI。
    let source_cfg = legacy_config();
    // 只有 lang 的最小配置不应把旧 serde 默认值当成用户偏好。
    assert_eq!(
        settings_from_source(&source_cfg, "lang = \"zh-CN\"\n"),
        Settings::default()
    );
    let source = "[custom_chat]\nhide_chat_img = true\n";
    let mapped = settings_from_source(&source_cfg, source);
    assert!(mapped.hide_images);
    assert_eq!(mapped.send_key, SendKey::Enter);
    assert_eq!(mapped.reading.sticker_sort, StickerSort::Default);
    assert!(mapped.reading.fetch_history_on_open);
    assert_eq!(mapped.relation_network.max_labels, 350);
    // 旧版客户端完整配置段按显式字段映射全部对应项。
    let full = toml::to_string_pretty(&source_cfg).unwrap();
    let mapped = settings_from_source(&source_cfg, &full);
    assert_eq!(mapped, settings_from_legacy(&source_cfg));
}

#[test]
fn cpui_section_presence_distinguishes_missing_from_saved_defaults() {
    let plain = IcaCfg::default();
    assert!(plain.cpui.is_empty());
    let encoded = toml::to_string_pretty(&plain).unwrap();
    assert!(!encoded.contains("[cpui"), "{encoded}");

    let mut cfg = IcaCfg::default();
    cfg.cpui.set(false, Settings::default());
    let encoded = toml::to_string_pretty(&cfg).unwrap();
    assert!(encoded.contains("[cpui.demo]"), "{encoded}");
    assert!(!encoded.contains("[cpui.bridge]"), "{encoded}");
    let decoded: IcaCfg = toml::from_str(&encoded).unwrap();
    assert_eq!(decoded.cpui.get(false), Some(&Settings::default()));
    assert_eq!(decoded.cpui.get(true), None);

    // 通知级别越界时运行态收口到 1–5，不改变默认值语义。
    let mut settings = Settings {
        send_key: SendKey::ShiftEnter,
        ..Settings::default()
    };
    settings.reading.notify_level = 9;
    let normalized = settings.clone().normalized();
    assert_eq!(normalized.reading.notify_level, 5);
    settings.reading.notify_level = 0;
    settings.normalize();
    assert_eq!(settings.reading.notify_level, 1);
}
