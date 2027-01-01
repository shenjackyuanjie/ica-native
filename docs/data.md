# 数据目录与一次性迁移

[返回项目首页](../README.md) · [配置与排障](configuration.md) · [只读历史库](usage.md#离线演示与只读历史库)

## 默认数据根

运行数据统一落在平台本地数据根（默认目录）：

- Windows：`%LOCALAPPDATA%\ica-native`
- Linux：`$XDG_DATA_HOME/ica-native`，否则 `~/.local/share/ica-native`
- macOS：`~/Library/Application Support/ica-native`

## 目录布局

- `groups/<account-key>.json`（演示为 `demo.json`）：CPUI 本地分组覆盖。
- `shortcuts.json`、`assistant.json`：快捷会话与群助手折叠状态。
- `lock.json`：本机口令锁记录（只保存加盐哈希）。
- `drafts/<account-key>/<room-id>.json` 与 `drafts/<account-key>/carry.json`：按账号与协议会话号保存的草稿，以及开启「切会话平移草稿」时使用的账号级携带文件。
- `stickers/`：本地贴图唯一根，可含一层分类目录。
- `data/databases/<uin>.db`：本地历史库（SQLite，运行时可能伴生 `-wal`/`-shm`/`-journal`）。
- `room_downloads.json`：按会话自动下载规则。
- `logs/ica-native.log.YYYY-MM-DD-HH-mm`：应用日志按 UTC 分钟切分。排查问题时先将本地时间换算为 UTC；可用 `ICA_NATIVE_LOG` 或 `RUST_LOG` 调整级别（默认 `debug`），文件不可写时退回标准错误。
- `.migrations/<component>.done`：一次性迁移的类别完成标记。

## 路径与环境变量优先级

- `ICA_NATIVE_DATA_DIR` 是显式总根，优先级最高；设置后所有类别落在该根下，且不自动从任何默认旧目录导入。
- 未设总根时，已弃用的旧模块变量仍可单独覆盖并保持原语义：`ICA_CPUI_GROUPS_DIR`（其上一级也承载 `shortcuts.json` / `assistant.json`）、`ICA_CPUI_LOCK_DIR`、`ICA_CPUI_DRAFTS_DIR`、`ICA_CPUI_PREFERENCES_DIR`（仅决定旧 `room_downloads.json` 的位置；旧偏好 JSON 已不再读取）、`ICA_CPUI_DATA_DIR`、`ICA_CPUI_STICKERS_DIR`。被显式覆盖的类别不参与自动迁移，也不写新根。
- 默认下载目录：Windows 为 `%USERPROFILE%\Downloads\ica-native`，非 Windows 为临时目录下的 `ica-native-downloads`。优先级为偏好 `download_dir` > `ICA_NATIVE_DOWNLOADS_DIR` > 旧 `ICA_CPUI_DOWNLOADS_DIR` > 默认目录。
- 系统图片查看器的临时副本写入临时目录 `ica-native-images`。

## 一次性迁移

以默认数据根启动时，会在读取任何状态（包括应用锁）之前执行迁移，从旧 CPUI 根（Windows `%LOCALAPPDATA%\ica-cpui`；其他平台 `$XDG_DATA_HOME` 或 `~/.local/share` 下的 `ica-cpui`）复制缺失数据到新根：

- 只复制、不移动、不删除、不改写旧源；目标已存在一律保留目标；不跟随符号链接；损坏内容（含 `lock.json`）原样复制，锁记录迁移后仍保持锁定或损坏恢复路径。
- 每个类别完成后写入 `<data-root>/.migrations/<component>.done`；失败类别不写标记并在下次启动重试；完成后用户在新根删除或修改的文件不会复活。
- SQLite 历史库连同 `-wal`/`-shm`/`-journal` 附属文件复制；目标已有同名主库时整个库让位给目标。
- 贴图最终根为 `<data-root>/stickers`，未完成时按候选顺序去重导入：旧 `ica-cpui/stickers` > TOML `sticker_path` > Icalingua++ stickers 目录 > 0.1.x 使用的数据目录（Windows `%APPDATA%\ica-native\stickers`；Linux 为 `$XDG_DATA_HOME` 或 `~/.local/share` 下的 `ica-native/stickers`；macOS 为 `~/Library/Application Support/ica-native/stickers`）。只复制合法文件名的一层根文件与一层分类文件，扩展名限 png/jpg/jpeg/gif/webp，单文件不超过 16 MiB；跳过隐藏项、临时文件、更深层级与符号链接。`sticker_path` 已不属于 `IcaCfg`、常规加载与偏好保存会忽略并移除它，但在这项一次性迁移尚未完成时，迁移器仍会从原始 TOML 局部读取该遗留字符串作为候选（配置文件取显式 `--config`/`--bridge`，否则默认配置路径）；迁移完成后再改它不会生效。

## 分组语义

Bridge 下发的 `setAllChatGroups` 是基线；在 CPUI 编辑并保存后生成本地覆盖并优先显示，不回写 Bridge；「恢复默认分组」删除本地覆盖并回到最新服务器/演示分组。只迁移 `ica-cpui/groups` 中的 CPUI 本地覆盖。
