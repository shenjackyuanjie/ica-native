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
