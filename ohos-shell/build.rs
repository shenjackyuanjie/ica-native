use std::env;

fn main() {
    napi_build_ohos::setup();
    // 连接参数只从本机环境注入 HAP，不把私钥写进源码或版本库。
    for name in [
        "ICA_OHOS_BRIDGE_NAME",
        "ICA_OHOS_BRIDGE_URL",
        "ICA_OHOS_BRIDGE_PRIVATE_KEY",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
        if let Ok(value) = env::var(name) {
            println!("cargo:rustc-env={name}={value}");
        }
    }
}
