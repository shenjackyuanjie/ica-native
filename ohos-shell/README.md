# ica-native OpenHarmony 外壳

该工程把 `ica-native` 的完整 CPUI 窗口接入 OpenHarmony `NativeAbility`。会话列表、群聊消息、历史拉取和消息卡片直接复用桌面端的 `Chat`/`chat::shell` 渲染，不在壳工程维护第二套 UI；Bridge 连接仍由 `ica-core` 驱动。

## 注入连接配置

连接参数不写入源码。构建 HAP 前，在本机环境设置以下变量：

- `ICA_OHOS_BRIDGE_NAME`：Bridge 展示名；
- `ICA_OHOS_BRIDGE_URL`：Bridge 的 `http://`、`https://`、`ws://` 或 `wss://` 地址；
- `ICA_OHOS_BRIDGE_PRIVATE_KEY`：Bridge 的 32 字节 Ed25519 私钥十六进制文本。

`build.rs` 只把这些变量注入当前构建产物，不会把签名配置或连接参数写入版本库。设备测试完成后，签名配置应恢复为不含证书和密码的模板。

## 构建与实机验证

先用 `ohrs build -p ica-native-ohos-shell -a arm64 --dist dist` 生成 ARM64 原生库，
再将 `dist/arm64-v8a/libica_native_ohos_shell.so` 更新到 `ohos/entry/libs/arm64-v8a/`，
确保 DevEco 工程打包的是本次 Rust 构建，而不是上一次缓存的库。随后在本目录执行：

```powershell
devecocli signature generate --product default
devecocli build --modules entry --build-mode debug
hdc install -r entry/build/default/outputs/default/entry-default-signed.hap
```

自动调试签名仅用于本机验证；验证结束后不要提交 `build-profile.json5` 中的签名材料。
