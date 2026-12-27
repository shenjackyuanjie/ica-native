//! 桌面入口与 OpenHarmony 原生窗口入口。

#[cfg(target_env = "ohos")]
fn main() -> anyhow::Result<()> {
    // OpenHarmony 由独立的 NativeAbility 壳负责窗口生命周期；桌面业务入口
    // 不参与该目标的编译，避免把桌面专用的网络、音频和系统集成带入壳工程。
    Ok(())
}

#[cfg(not(target_env = "ohos"))]
fn main() -> anyhow::Result<()> {
    ica_native::desktop_entry::main()
}
