# 开发指南

[返回项目首页](../README.md) · [测试指南](testing/README.md) · [发布流程](releasing.md)

## 项目结构

本仓库是 Rust 2024 workspace：

- `ica-native/`：默认成员 `ica-native`，CPUI 桌面客户端。界面使用 crates.io 发布的 CPUI 0.4.3 以 CPU 软件绘制，不依赖 GPU 图形后端。
- `ica-core/`：Socket.IO 协议核心与共享 WAV 编解码。
- `ica-config/`：`ica_native.toml` 配置模型（Bridge、Noticer、主窗几何与 CPUI 偏好）、统一数据路径与一次性数据迁移。
- `skills/` 与 `docs/`：Noticer 上报技能与用户／开发文档。

功能对照见 [CPUI 与 ICA 桌面版对照](cpui-parity.md)。旧滚轮倍率与光标修复的来历见 [CPUI fork 补丁记录](cpui-fork.md)。

## 构建与检查

测试组织、命令与人工复查见 [测试指南](testing/README.md)。在仓库根目录常用：

```powershell
cargo build --release --locked
# 默认测试 CPUI（package ica-native）；三个 crate 的全量测试见下一条
cargo test --offline --locked
cargo test --offline --locked --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline --locked -- -D warnings
```

默认 `cargo test --offline --locked` 只运行 CPUI；`--workspace` 同时运行 CPUI、`ica-core`、`ica-config`。离线参数要求依赖已缓存；首次联网构建可去掉 `--offline`，保留 `--locked` 以匹配提交的锁文件。项目验证使用过 stable Rust 1.100.1。Linux 构建需 `pkg-config`、ALSA 和 Fontconfig 开发包，可参考[发布 CI](../.github/workflows/release.yml)安装依赖。CPUI 当前依赖与历史补丁记录见 [CPUI fork 补丁记录](cpui-fork.md)。

## 开发、测试与正式版本

关于页会区分三种构建：`cargo run` / `cargo test` 产生的调试构建显示「调试模式」；
release 但不是正式版本标签的构建显示「测试版本」，并附带来源、短提交号和构建时间；
只有名称与 `Cargo.toml` 版本一致的 Git 标签构建才显示正式版本。CI 通过
`GITHUB_REF_NAME`、`GITHUB_SHA` 和 `ICA_BUILD_TIME` 写入这些信息；本地构建缺少变量时
显示 `local`，不会把未确认的分支或提交伪装成正式版。

外观还提供 Winc 官方公开色板的独立颜色重实现：Winc 晴昼、Winc 宣纸、Winc 夜航和
Winc 远山。实现只采用公开的配色数值与名称，不复制 [Winc 官方仓库](https://github.com/DEEIX-AI/Winc)
的 GPL 源代码；Winc 原项目的许可证仍以其仓库为准。
