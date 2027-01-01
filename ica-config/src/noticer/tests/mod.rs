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
            allow_direct: true,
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

fn room(room_id: i64) -> NoticerRoom {
    NoticerRoom {
        room_id,
        description: String::new(),
    }
}

#[test]
fn noticer_token_rules_require_enabled_token_unique_and_without_whitespace() {
    // 启用后至少需要一个带令牌的启用账号；关闭时完全忽略 Noticer 字段。
    let error = enabled().validate(&[bridge("main", "")]).unwrap_err();
    assert!(error.to_string().contains("至少需要"));
    enabled().validate(&[bridge("main", "token-main")]).unwrap();
    NoticerConfig::default()
        .validate(&[bridge("main", "")])
        .unwrap();

    // 启用账号之间令牌不得重复；停用账号不参与冲突判断。
    let error = enabled()
        .validate(&[bridge("main", "same"), bridge("second", "same")])
        .unwrap_err();
    assert!(error.to_string().contains("重复"));
    let mut disabled = bridge("second", "same");
    disabled.enable = false;
    enabled()
        .validate(&[bridge("main", "same"), disabled])
        .unwrap();

    // 令牌不得包含控制字符或仅由空白组成。
    let error = enabled()
        .validate(&[bridge("main", "bad\ntoken")])
        .unwrap_err();
    assert!(error.to_string().contains("token"));
    let error = enabled().validate(&[bridge("main", "   ")]).unwrap_err();
    assert!(error.to_string().contains("token"));
}

#[test]
fn noticer_rooms_require_valid_id_name_and_an_owning_token() {
    let mut main = bridge("main", "token-main");
    main.noticer.rooms.insert("notice".to_string(), room(-100));
    enabled().validate(&[main.clone()]).unwrap();

    // 房间必须挂在持有令牌的账号下。
    main.noticer.token.clear();
    let error = enabled().validate(&[main]).unwrap_err();
    assert!(error.to_string().contains("配置了房间但未配置 token"));

    // 未配置令牌且没有房间的账号不参与 Noticer，不影响其他账号启动。
    enabled()
        .validate(&[bridge("main", "token-main"), bridge("second", "")])
        .unwrap();

    // room_id 不能为 0，房间名不能带首尾空白。
    // 无显示名时账号键回退到地址，校验错误不得把地址或房间名写入启动日志。
    let mut zero_room = bridge("", "token-main");
    zero_room.url = "https://example.invalid/secret".into();
    zero_room
        .noticer
        .rooms
        .insert("private-room".into(), room(0));
    let error = enabled().validate(&[zero_room]).unwrap_err().to_string();
    assert!(!error.contains("secret") && !error.contains("private-room"));
    let mut padded_name = bridge("main", "token-main");
    padded_name
        .noticer
        .rooms
        .insert(" padded ".to_string(), room(-1));
    assert!(enabled().validate(&[padded_name]).is_err());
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
    // 调试输出绝不能泄露令牌明文。
    let rendered = format!("{:?}", cfg.bridges);
    assert!(!rendered.contains("token-main"));
    let rendered_noticer = format!("{:?}", cfg.bridges[0].noticer);
    assert!(!rendered_noticer.contains("token-main"));
    assert!(rendered_noticer.contains("<redacted>"));

    // 私钥错误仍只由主配置校验拦截。
    let mut broken = cfg;
    broken.bridges[0].private_key = "00".to_string();
    assert!(broken.validate_private_keys().is_err());
}
