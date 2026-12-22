# ica-native

Icalingua 桌面客户端的 Rust 原生实现。通过 Icalingua Bridge 收发消息，也可离线体验或只读打开本地历史库。项目最初从 [shenbot](https://github.com/shenjackyuanjie/icalingua-bridge-bot) 的客户端演化而来。

默认分支为 `main`，默认构建的 Cargo 包和可执行文件都叫 `ica-native`。界面使用 crates.io 的 CPUI 0.4.3，以 CPU 软件绘制，不依赖 GPU 图形后端。

## 安装与构建

从 [GitHub Releases](https://github.com/shenjackyuanjie/ica-native/releases) 下载对应平台和架构的附件：Windows x64 / ARM64、Linux x64、macOS ARM64。Windows 可直接运行 `.exe`；Linux / macOS 先对下载的文件运行 `chmod +x`，再从终端启动。macOS 提供未签名的终端启动产物，不提供签名安装包。

也可以安装 stable Rust 工具链（Bridge 传输依赖要求至少 Rust 1.95），在仓库根目录构建：

```powershell
cargo build --release --locked
# Windows：target/release/ica-native.exe
# Linux / macOS：target/release/ica-native
```

首次构建需要联网，依赖已缓存时可加 `--offline`。本文档跟随源码；已公开的版本和附件以 Releases 为准，变更见[更新日志](CHANGELOG.md)。

## 启动与运行

| 目的 | 启动方式 |
| --- | --- |
| 连接 Bridge | 双击程序或执行 `ica-native`；默认先找工作目录、再找程序旁边的 `ica_native.toml`。 |
| 指定连接配置 | `ica-native --config <TOML 路径>`；首次连接见[配置指南](docs/configuration.md#连接模式)。 |
| 无账号体验 | `ica-native --offline`，不连接 Bridge。 |
| 查看本地历史 | `ica-native --read-only <账号或 .db 路径>`，不发送、不写入历史库。 |

若下载的附件名带版本号，请用实际文件名替换示例中的 `ica-native`。用源码直接启动时，将客户端参数放在 `--` 后，例如 `cargo run --release -- --offline`；仅给 Cargo 传 `--offline` 不会让客户端离线。

## 使用说明

- [使用指南](docs/usage.md)：启动参数、会话与多选、QQ 工具与闪传、字体偏好、媒体和应用内更新。
- [配置与排障](docs/configuration.md)：Bridge 配置示例、加载优先级、偏好存放、旧版配置迁移。
- [数据目录与迁移](docs/data.md)：历史库、草稿、贴图、日志和下载的位置。
- [进程内 Noticer](docs/noticer.md)：账号与房间配置、发送／提问 API 和进度上报技能。

## 开发与测试

- [开发指南](docs/development.md)：工作区结构、构建与检查。
- [测试指南](docs/testing/README.md)与[离线演示覆盖清单](docs/testing/offline-demo.md)：自动化测试、离屏回归和人工复查。
- [发布流程](docs/releasing.md)：平台附件、候选版标签与 CI 校验。
- [CPUI 与 ICA 桌面版对照](docs/cpui-parity.md)：功能覆盖与尚待验证的边界。
- [CPUI fork 补丁记录](docs/cpui-fork.md)：现行官方依赖和历史滚轮、光标补丁。

### 旧链接导航

- <a name="项目结构"></a> 项目结构：[开发指南](docs/development.md#项目结构)。
- <a name="应用内更新"></a><a name="会话托盘与桌面"></a><a name="偏好输入与媒体"></a><a name="本地历史库"></a><a name="离线演示与只读历史库"></a> 使用细节：[应用内更新](docs/usage.md#应用内更新)、[会话与托盘](docs/usage.md#会话托盘与桌面)、[偏好与媒体](docs/usage.md#偏好输入与媒体)、[离线演示与只读历史库](docs/usage.md#离线演示与只读历史库)。
- <a name="配置与兼容"></a><a name="连接模式"></a><a name="从-01-迁移配置"></a><a name="cpui-偏好与语言"></a> 配置细节：[连接模式](docs/configuration.md#连接模式)、[从 0.1 迁移配置](docs/configuration.md#从-01-迁移配置)、[CPUI 偏好与语言](docs/configuration.md#cpui-偏好与语言)。
- <a name="进程内-noticer发送与提问上报"></a><a name="数据目录与一次性迁移"></a><a name="一次性迁移"></a> 其余参考：[Noticer 发送与提问](docs/noticer.md)、[数据目录与一次性迁移](docs/data.md)。

## 致谢

非常感谢以下 AI 在开发过程中的贡献（排名不分先后，想起来谁是谁）：

- Kimi K2 thinking
- Kimi K2.5
- Kimi K3
- GPT 5.2
- GPT 5.5
- GPT 5.6 Sol
- GPT 5.6 Luna
- GPT 6 Astra
- GPT 6.1 Sol
- GPT 6.2 Sol
- GPT 6.2 Astra
- GPT 6.3 Astra
- GPT Image 2.6
- Step 5 Preview
- Step 5
- DeepSeek V4 Flash Preview
- DeepSeek V4 Flash 0731
- DeepSeek V4 Flash Vision Exp
- DeepSeek V4.1 Flash 1017
- DeepSeek V4.1 Flash 1214
- Claude Sonnet 5.5
- Cluade Opus 4.7
- Claude Opus 4.8
- Claude Opus 5.5
- Claude Fable 5 (只用了一次)
- Gemini 4 Hydrogen
- Gemini 4 Neon
- Gemini 4 Helium (其实官方命名方式把4去了，但我觉得就带着也挺好)
