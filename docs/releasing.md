# 客户端发布

[GitHub Releases](https://github.com/shenjackyuanjie/ica-native/releases) · [发布工作流](../.github/workflows/release.yml) · [更新日志](../CHANGELOG.md) · [客户端下载与更新](usage.md#应用内更新)

## 候选版准备

1. 在 `main` 同步[应用包清单](../ica-native/Cargo.toml)、[锁文件](../Cargo.lock)与对应版本的更新日志；文档如有版本说明，也要核对与附件一致。准备中的 RC 不是已发布版本：GitHub Releases 公开前，不提供该 RC 的下载承诺。
2. 按[测试指南](testing/README.md)跑适用的测试和静态检查，验证发布构建。确认目标提交、版本号和变更说明，再由维护者打与应用版本一致的标签（如 `0.2.10-rc.15`，不带 `v`）。
3. 维护者推送版本标签后触发 GitHub Actions。也可在同一**标签**上手动运行发布工作流；不要选分支或移动旧标签。

## 发布矩阵

| 平台 | 附件命名 | 应用内更新 |
| --- | --- | --- |
| Windows x64 | `ica-native-windows-amd64-<版本>.exe` | 下载、备份、重启更新 |
| Windows ARM64 | `ica-native-windows-arm64-<版本>.exe` | 下载、备份、重启更新 |
| Linux x64 | `ica-native-linux-amd64-<版本>` | 用户自管便携程序可以原位更新；不要覆盖系统包 |
| macOS ARM64 | `ica-native-macos-arm64-<版本>` | 检查版本并打开发布页；未签名终端产物，暂不做原位更新 |

Linux 使用 Ubuntu 22.04 构建，运行需系统的 ALSA、字体配置和可用图形会话。Linux/macOS 从 GitHub 下载后需由用户执行 `chmod +x`。Linux ARM64 已能识别对应附件，但不在当前发布矩阵中。附件名含版本，不单独上传固定名 `ica-native.exe`。

## CI 校验和公开发布

每个目标先运行锁定的更新回归并编译。四个目标全部成功后，CI 验证可执行格式、架构及嵌入版本，生成 `SHA256SUMS`，并从对应版本更新日志生成发行说明。CI 先建立草稿，核对 GitHub 返回的附件大小和摘要都匹配才转为公开，公开后再验证一次。

RC 标为预发布，不替换最近正式版。CI 不覆盖已存在的 Release 或附件；若有同版本草稿，先核实草稿与附件，不要移动旧标签。
