use super::*;
use crate::IcaCfg;

#[test]
fn cpui_sections_are_independent_and_keep_current_values() {
    let plain = IcaCfg::default();
    assert!(plain.cpui.is_empty());
    let encoded = toml::to_string_pretty(&plain).unwrap();
    assert!(!encoded.contains("[cpui"), "{encoded}");

    let demo = Settings {
        hide_images: true,
        reading: Reading {
            clean_group_names: true,
            optimize_method: OptimizeMethod::None,
            sticker_sort: StickerSort::Oldest,
            ..Reading::default()
        },
        relation_network: crate::RelationNetworkSetting {
            max_labels: 42,
            ..Default::default()
        },
        ..Settings::default()
    };
    let bridge = Settings {
        send_key: SendKey::CtrlEnter,
        display: Display {
            zoom: Zoom::P110,
            ..Display::default()
        },
        reading: Reading {
            optimize_method: OptimizeMethod::Scroll,
            sticker_sort: StickerSort::Newest,
            ..Reading::default()
        },
        ..Settings::default()
    };

    let mut cfg = IcaCfg::default();
    cfg.cpui.set(false, demo.clone());
    let encoded = toml::to_string_pretty(&cfg).unwrap();
    assert!(encoded.contains("[cpui.demo]"), "{encoded}");
    assert!(!encoded.contains("[cpui.bridge]"), "{encoded}");
    assert!(!encoded.contains("[screen]"), "{encoded}");
    let decoded: IcaCfg = toml::from_str(&encoded).unwrap();
    assert_eq!(decoded.cpui.get(false), Some(&demo));
    assert_eq!(decoded.cpui.get(true), None);

    cfg.cpui.set(true, bridge.clone());
    let encoded = toml::to_string_pretty(&cfg).unwrap();
    let decoded: IcaCfg = toml::from_str(&encoded).unwrap();
    assert_eq!(decoded.cpui.get(false), Some(&demo));
    assert_eq!(decoded.cpui.get(true), Some(&bridge));
    assert!(
        encoded.contains("optimize_method = \"scroll\""),
        "{encoded}"
    );
    assert!(encoded.contains("sticker_sort = \"newest\""), "{encoded}");
    assert!(encoded.contains("zoom = \"110\""), "{encoded}");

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

#[test]
fn display_palette_keeps_legacy_ica_flags_and_accepts_winc_choices() {
    let mut display = Display::default();
    assert_eq!(display.palette(true), ThemePalette::Default);
    display.dark_palette = ThemePalette::Ica;
    assert_eq!(display.palette(true), ThemePalette::Ica);
    display.dark_palette = ThemePalette::Default;
    display.dark_palette = ThemePalette::WincNight;
    assert_eq!(display.palette(true), ThemePalette::WincNight);
    display.light_palette = ThemePalette::WincPaper;
    assert_eq!(display.palette(false), ThemePalette::WincPaper);
}

#[test]
fn old_ica_palette_flags_are_migrated_to_named_theme_fields() {
    let old = "[cpui.bridge.display]\nica_black = true\nica_white = false\n";
    let (migrated, changed) = migrate_theme_source(old).unwrap();
    assert!(changed);
    assert!(migrated.contains("dark_palette = \"ica\""), "{migrated}");
    assert!(!migrated.contains("ica_black"), "{migrated}");
    let cfg: IcaCfg = toml::from_str(&migrated).unwrap();
    assert_eq!(
        cfg.cpui.get(true).unwrap().display.palette(true),
        ThemePalette::Ica
    );
}

#[test]
fn room_list_density_preserves_old_layout_and_accepts_an_independent_override() {
    let cfg: IcaCfg = toml::from_str(
        "[cpui.demo.reading]\n density = \"Qq2008\"\n[cpui.bridge.reading]\n density = \"Plain\"\n room_list_density = \"Comfortable\"",
    )
    .unwrap();
    let old = cfg.cpui.demo.unwrap().reading;
    assert_eq!(old.room_list_density(), RoomListDensity::Compact);
    let separate = cfg.cpui.bridge.unwrap().reading;
    assert_eq!(separate.density, Density::Plain);
    assert_eq!(separate.room_list_density(), RoomListDensity::Comfortable);
}

#[test]
fn legacy_chat_image_limit_defaults_to_32_mib_and_hand_edits_are_bounded() {
    let mut cfg: IcaCfg = toml::from_str(
        "[cpui.demo.reading]\noriginal_images = true\n[cpui.bridge.reading]\nchat_image_limit_mib = -1",
    )
    .unwrap();
    assert_eq!(
        cfg.cpui
            .get(false)
            .unwrap()
            .reading
            .chat_image_limit_bytes(),
        32 << 20
    );
    let mut bridge = cfg.cpui.bridge.take().unwrap();
    assert_eq!(bridge.reading.chat_image_limit_bytes(), 8 << 20);
    assert!(
        !bridge.reading.archive_large_chat_images,
        "旧配置不得自动落盘"
    );
    bridge.reading.chat_image_limit_mib = i64::MAX;
    bridge.normalize();
    assert_eq!(bridge.reading.chat_image_limit_mib, 1024);
    assert_eq!(bridge.reading.chat_image_limit_bytes(), 1 << 30);
}

#[test]
fn chat_image_concurrency_is_bounded_and_mirror_is_opt_in() {
    let cfg: IcaCfg = toml::from_str(
        "[cpui.bridge.reading]\nchat_image_concurrency = 99\nlocal_database_mirror = true",
    )
    .unwrap();
    let reading = cfg.cpui.bridge.unwrap().reading.normalized();
    assert_eq!(reading.chat_image_concurrency, 20);
    assert!(reading.local_database_mirror);
    assert_eq!(Reading::default().chat_image_concurrency, 5);
    assert!(!Reading::default().local_database_mirror);
}

#[test]
fn chat_file_upload_limit_defaults_to_four_gib_and_normalizes_manual_edits() {
    let cfg: IcaCfg =
        toml::from_str("[cpui.bridge.reading]\nchat_file_upload_limit_mib = 32").unwrap();
    let mut reading = cfg.cpui.bridge.unwrap().reading;
    assert_eq!(
        Reading::default().chat_file_upload_limit_bytes(),
        4 * (1 << 30)
    );
    assert_eq!(reading.normalized().chat_file_upload_limit_mib, 64);
    reading.chat_file_upload_limit_mib = i64::MAX;
    assert_eq!(
        reading.normalized().chat_file_upload_limit_bytes(),
        4 * (1 << 30)
    );
}

#[test]
fn chat_image_cache_days_default_for_old_configs_and_bound_hand_edits() {
    let cfg: IcaCfg = toml::from_str(
        "[cpui.demo.reading]\noriginal_images = true\n[cpui.bridge.reading]\nchat_image_cache_days = 0",
    )
    .unwrap();
    assert_eq!(
        cfg.cpui.get(false).unwrap().reading.chat_image_cache_days,
        7
    );
    let mut reading = cfg.cpui.bridge.unwrap().reading;
    assert_eq!(reading.normalized().chat_image_cache_days, 1);
    reading.chat_image_cache_days = 45;
    assert_eq!(reading.normalized().chat_image_cache_days, 30);
}
