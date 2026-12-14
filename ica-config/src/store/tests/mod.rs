use super::*;

#[test]
fn server_owned_chat_groups_are_not_persisted_or_loaded() {
    let mut config = IcaCfg::default();
    config
        .chat_groups
        .groups
        .push(super::super::chat_groups::ChatGroup::new(
            "服务端分组",
            vec![123],
        ));

    let encoded = toml::to_string(&config).unwrap();
    assert!(!encoded.contains("chat_groups"));

    let decoded: IcaCfg = toml::from_str(
        r#"
            [[chat_groups.groups]]
            name = "旧本地分组"
            rooms = [123]
        "#,
    )
    .unwrap();
    assert!(decoded.chat_groups.groups.is_empty());
}

#[test]
fn missing_screen_stays_unset_while_explicit_screen_survives_a_round_trip() {
    let plain: IcaCfg = toml::from_str("lang = \"zh-CN\"\n").unwrap();
    assert!(plain.screen.is_none());
    let encoded = toml::to_string_pretty(&plain).unwrap();
    assert!(!encoded.contains("[screen]"), "{encoded}");
    let reloaded: IcaCfg = toml::from_str(&encoded).unwrap();
    assert!(reloaded.screen.is_none());

    // 显式值即使恰好等于旧默认 1024×768，也必须继续落盘而不是被当作未配置省略。
    let configured: IcaCfg = toml::from_str(
        "[screen]\nwidth = 1024.0\nheight = 768.0\nvsync = false\nrenderer = \"wgpu\"\nwgpu_backend = \"vulkan\"\ncentered = true\n",
    )
    .unwrap();
    let saved = toml::to_string_pretty(&configured).unwrap();
    assert!(saved.contains("[screen]"), "{saved}");
    let reloaded: IcaCfg = toml::from_str(&saved).unwrap();
    let screen = reloaded.screen.expect("显式 [screen] 不能被省略");
    assert_eq!(
        (screen.width, screen.height, screen.vsync, screen.centered),
        (1024.0, 768.0, false, true)
    );
    assert_eq!(screen.renderer, crate::RendererBackend::Wgpu);
    assert_eq!(screen.wgpu_backend, crate::WgpuBackend::Vulkan);
}

#[test]
fn command_line_config_path_has_priority() {
    let (path, source) = resolve_config_path(["--config", "custom.toml"]);
    assert_eq!(path, PathBuf::from("custom.toml"));
    assert_eq!(source, ConfigPathSource::CommandLine);
}
