use super::*;
use crate::{IcaBridge, IcaCfg};

fn bridge(name: &str, token: &str) -> IcaBridge {
    IcaBridge {
        name: name.to_string(),
        url: "ws://127.0.0.1:9999".to_string(),
        private_key: String::new(),
        enable: true,
        allow_protocol_mismatch: false,
        noticer: NoticerBridgeConfig {
            token: token.to_string(),
            rooms: BTreeMap::new(),
        },
    }
}

fn enabled() -> NoticerConfig {
    NoticerConfig {
        enabled: true,
        ..NoticerConfig::default()
    }
}

#[test]
fn noticer_requires_a_token_on_at_least_one_enabled_account() {
    let error = enabled().validate(&[bridge("main", "")]).unwrap_err();
    assert!(error.to_string().contains("至少需要"));
    enabled().validate(&[bridge("main", "token-main")]).unwrap();
    // 关闭时完全忽略 Noticer 字段。
    NoticerConfig::default()
        .validate(&[bridge("main", "")])
        .unwrap();
}

#[test]
fn noticer_tokens_are_unique_and_have_no_whitespace() {
    let mut duplicated = bridge("main", "same");
    duplicated.enable = true;
    let error = enabled()
        .validate(&[duplicated, bridge("second", "same")])
        .unwrap_err();
    assert!(error.to_string().contains("重复"));

    // 停用的账号不参与令牌冲突。
    let mut disabled = bridge("second", "same");
    disabled.enable = false;
    enabled()
        .validate(&[bridge("main", "same"), disabled])
        .unwrap();

    let error = enabled()
        .validate(&[bridge("main", "bad\ntoken")])
        .unwrap_err();
    assert!(error.to_string().contains("token"));
    let error = enabled().validate(&[bridge("main", "   ")]).unwrap_err();
    assert!(error.to_string().contains("token"));
}

#[test]
fn noticer_rooms_belong_to_a_token_holding_account() {
    let mut main = bridge("main", "token-main");
    main.noticer.rooms.insert(
        "notice".to_string(),
        NoticerRoom {
            room_id: -100,
            description: String::new(),
        },
    );
    enabled().validate(&[main.clone()]).unwrap();

    main.noticer.token.clear();
    let error = enabled().validate(&[main]).unwrap_err();
    assert!(error.to_string().contains("配置了房间但未配置 token"));

    // 未配置令牌且没有房间的账号不参与 Noticer，不影响其他账号启动。
    let second = bridge("second", "");
    enabled()
        .validate(&[bridge("main", "token-main"), second])
        .unwrap();
}

#[test]
fn noticer_rejects_zero_room_id_and_blank_names() {
    let mut main = bridge("main", "token-main");
    main.noticer.rooms.insert(
        "zero".to_string(),
        NoticerRoom {
            room_id: 0,
            description: String::new(),
        },
    );
    assert!(enabled().validate(&[main.clone()]).is_err());
    main.noticer.rooms.clear();
    main.noticer.rooms.insert(
        " padded ".to_string(),
        NoticerRoom {
            room_id: -1,
            description: String::new(),
        },
    );
    assert!(enabled().validate(&[main]).is_err());
}

#[test]
fn noticer_token_debug_is_redacted() {
    let config = bridge("main", "secret-token-value").noticer;
    let rendered = format!("{config:?}");
    assert!(!rendered.contains("secret-token-value"));
    assert!(rendered.contains("<redacted>"));
}

#[test]
fn noticer_validation_is_independent_and_old_global_token_config_is_not_migrated() {
    let key = "00".repeat(32);
    let old_source = format!(
        "[[bridges]]\nname = 'main'\nurl = 'ws://127.0.0.1:9999'\nprivate_key = '{key}'\n\
         [noticer]\nenabled = true\nauth_token = 'old-global-token'\ndirect_token = 'old-direct'\n\
         default_bridge = 'main'\n[noticer.rooms.notice]\nroom_id = -1\nbridge = 'main'\n"
    );
    let cfg: IcaCfg = toml::from_str(&old_source).unwrap();
    assert!(cfg.noticer.enabled);
    // 旧全局令牌/房间不迁移到 per-bridge schema，Noticer 校验失败。
    assert!(cfg.bridges[0].noticer.token.is_empty());
    assert!(cfg.noticer.validate(&cfg.bridges).is_err());
    // 但主配置校验只看私钥，不被 Noticer 规则挡住。
    cfg.validate_private_keys().unwrap();

    let new_source = format!(
        "[[bridges]]\nname = 'main'\nurl = 'ws://127.0.0.1:9999'\nprivate_key = '{key}'\n\
         [bridges.noticer]\ntoken = 'token-main'\n\
         [bridges.noticer.rooms.notice]\nroom_id = -1\ndescription = '提醒'\n\
         [noticer]\nenabled = true\n"
    );
    let cfg: IcaCfg = toml::from_str(&new_source).unwrap();
    cfg.validate_private_keys().unwrap();
    cfg.noticer.validate(&cfg.bridges).unwrap();
    assert_eq!(cfg.bridges[0].noticer.rooms["notice"].room_id, -1);
    let rendered = format!("{:?}", cfg.bridges);
    assert!(!rendered.contains("token-main"));

    // 私钥错误仍只由主配置校验拦截。
    let mut broken = cfg;
    broken.bridges[0].private_key = "00".to_string();
    assert!(broken.validate_private_keys().is_err());
}
