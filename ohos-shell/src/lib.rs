//! OpenHarmony 窗口入口。
//!
//! OpenHarmony 不再维护一套简化的消息 UI：Ability 只负责把窗口交给 CPUI，
//! 具体会话列表、群聊消息、历史拉取和消息卡片全部复用 `ica-native` 桌面实现。

#![cfg(target_env = "ohos")]

use cpui::{OpenHarmonyApp, Options};
use ica_core::BridgeConfig;
use openharmony_ability_derive::ability;

fn build_connection_config() -> Option<BridgeConfig> {
    if let (Some(name), Some(url), Some(private_key)) = (
        option_env!("ICA_OHOS_BRIDGE_NAME"),
        option_env!("ICA_OHOS_BRIDGE_URL"),
        option_env!("ICA_OHOS_BRIDGE_PRIVATE_KEY"),
    ) {
        return Some(BridgeConfig {
            name: name.to_owned(),
            url: url.to_owned(),
            private_key: private_key.to_owned(),
            enable: true,
            allow_protocol_mismatch: true,
        });
    }
    None
}

/// ArkTS Ability 创建 XComponent 后，由 NativeAbility 调用此入口。
#[ability]
fn openharmony(app: OpenHarmonyApp) {
    ohos_hilog_binding::log::init_once(
        ohos_hilog_binding::log::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("ica_native"),
    );
    let shell = if let Some(config) = build_connection_config() {
        match ica_native::App::from_ohos_bridge(config) {
            Ok(shell) => shell,
            Err(error) => {
                log::error!("OpenHarmony Bridge 初始化失败：{error}");
                return;
            }
        }
    } else {
        ica_native::App::from_ohos_welcome()
    };
    log::info!("OpenHarmony 复用桌面 Chat UI，开始启动 CPUI 事件循环");
    if let Err(error) = cpui::run(app, Options::new("Icalingua++"), shell) {
        log::error!("ica-native OpenHarmony 窗口启动失败：{error}");
    }
}
