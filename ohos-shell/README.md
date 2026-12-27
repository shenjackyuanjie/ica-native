# ica-native OpenHarmony 外壳

该工程把 `ica-native` 的完整 CPUI 窗口接入 OpenHarmony `NativeAbility`。会话列表、群聊消息、历史拉取和消息卡片直接复用桌面端的 `Chat`/`chat::shell` 渲染，不在壳工程维护第二套 UI；Bridge 连接仍由 `ica-core` 驱动。

## 注入连接配置

连接参数不写入源码。构建 HAP 前，在本机环境设置以下变量：

- `ICA_OHOS_BRIDGE_NAME`：Bridge 展示名；
- `ICA_OHOS_BRIDGE_URL`：Bridge 的 `http://`、`https://`、`ws://` 或 `wss://` 地址；
- `ICA_OHOS_BRIDGE_PRIVATE_KEY`：Bridge 的 32 字节 Ed25519 私钥十六进制文本。

`build.rs` 只把这些变量注入当前构建产物，不会把签名配置或连接参数写入版本库。设备测试完成后，签名配置应恢复为不含证书和密码的模板。

## 构建与实机验证

Windows 下优先使用统一脚本，默认构建 release 原生库与 HAP：

```powershell
.\scripts\build-ohos.ps1 -Mode release -AutoSign -Install
```

常用参数：

- `-Mode debug|release`：选择 DevEco 构建模式，默认 `release`；
- `-AutoSign`：调用 DevEco CLI 自动生成本机调试签名；
- `-Install`：构建成功后安装已签名 HAP；
- `-SkipNative`：复用已有 `dist-<mode>` 原生库；
- `-CleanAfterBuild`：构建/安装后删除本次生成的 HAP、原生库和中间目录。

脚本只安装 `entry-default-signed.hap`，不会安装 unsigned HAP；自动签名写入的
`build-profile.json5` 仍是本机敏感文件，验证后请自行恢复或清理，不能提交。

也可以手动执行以下步骤：

先用 `ohrs build -p ica-native-ohos-shell -a arm64 --dist dist` 生成 ARM64 原生库，
再将 `dist/arm64-v8a/libica_native_ohos_shell.so` 更新到 `ohos/entry/libs/arm64-v8a/`，
确保 DevEco 工程打包的是本次 Rust 构建，而不是上一次缓存的库。随后在本目录执行：

```powershell
devecocli signature generate --product default
devecocli build --modules entry --build-mode debug
hdc install -r entry/build/default/outputs/default/entry-default-signed.hap
```

自动调试签名仅用于本机验证；验证结束后不要提交 `build-profile.json5` 中的签名材料。
