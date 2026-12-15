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
