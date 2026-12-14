# ica-native

icalingua but native

> 其实就是 [shenbot](https://github.com/shenjackyuanjie/icalingua-bridge-bot) 的客户端版本
>
> 所以技术栈几乎就是把那边的东西 cp 了一份过来

- 非常感谢以下 AI 在开发过程中的贡献
- 排名不分先后（想起来谁是谁）
  - Kimi K2.5
  - GPT 5.2
  - GPT 5.5
  - GPT 5.6 Sol
  - GPT 5.6 Luna
  - DeepSeek V4 Flash Preview
  - DeepSeek V4 Flash 0731
  - Claude Opus 4.8
  - Claude Fable 5 (只用了一次)
  - Kimi K2 thinking

## 项目结构

本仓库是 Rust workspace：

- 默认成员 `cpui/`，包名与可执行文件均为 `ica-native`（当前版本 0.3.0），即 CPUI 桌面客户端；
- `ica-core/`：Socket.IO 协议核心与共享 WAV 编解码；
- `ica-config/`：完整 `ica_native.toml` 配置模型、统一数据路径与一次性迁移；
- `vendor/cpui`：通过 `[patch.crates-io]` 使用的 CPUI 0.3.0 vendored 源码。

0.3.0 起原 egui 客户端已移除，CPUI 接管 `ica-native` 包名与默认入口。旧版本发布的 `ica-cpui.exe` 不会被自动覆盖，请改用新构建的 `ica-native.exe`（或 `target/release/ica-native.exe`）。历史版本的更新记录仍保留在 [CHANGELOG](CHANGELOG.md)。功能对照见 [CPUI 与 ICA 桌面版对照](docs/cpui-parity.md)。

## 启动

在仓库根目录执行：

```powershell
cargo run --release
cargo run --release -- --config "D:\path\ica_native.toml"
cargo run --release -- --offline
```

也可以显式指定包名 `cargo run --release -p ica-native`。配置路径按 `--config <路径>`（兼容 `--bridge <路径>`）、非空环境变量 `ICA_NATIVE_CONFIG`、当前工作目录的 `ica_native.toml` 依次确定。

无参数或双击启动会尝试连接配置中所有启用的 Bridge。CPUI 按完整 `ica_config::IcaCfg` 解析选定文件并校验 Bridge 地址、私钥与保留的 Noticer 配置；找不到或解析/校验失败时显示重试和重新选择入口，不会自动创建配置或静默改连其他配置。`Ctrl+O` 可手选 TOML 后确认连接；尚无可用账号和会话时可停止连接返回。配置编辑器只编辑当前选中的 TOML，保存前校验配置格式、Bridge 私钥与端点，失败不写盘。

显式指定 `--offline`（兼容 `offline`、`--demo`）或在恢复页点「离线体验」才使用模拟会话，不连接 Bridge，也不对外发送。离线演示与 `--read-only <账号或 .db 路径>` / `--offline <账号或 .db 路径>` 仍从同一份 `ica_native.toml` 读取并保存 `[cpui.demo]` 偏好与初始窗口尺寸；配置缺失、损坏或校验失败时保持演示可用，不创建或覆盖原文件，偏好仅本次运行生效并在偏好设置中提示。

Bridge 地址须包含主机，支持 `http://`、`https://`、`ws://` 和 `wss://`。CPUI 不改写协议、路径或查询参数；内部事件与会话按启用顺序生成的数字序号路由，重复名称只影响展示；错误提示不回显地址或私钥片段。**账号连接配置除偏好保存与注销外不会被改写，聊天不是只读的。** 真实模式下发送会提交给真实 Bridge；结果不明时请先核对聊天记录，避免重复发送。若提示「登录账号已变更，该连接已停止」，请确认 Bridge 当前登录账号，退出后用 `--bridge` 或 `--config` 重新启动。

## 配置与兼容

CPUI 读取并校验完整 `ica_native.toml`，偏好保存经 `ConfigStore` 原子写回整份配置：写入 `[cpui.demo]` / `[cpui.bridge]` 两个独立模式段，同步更新与 CPUI 偏好有明确对应关系的旧顶层字段。两段都缺失时按旧 CPUI JSON → 旧 egui 显式字段映射 → 默认值依次回退；已存在的段（即使全是默认值）始终优先。文件被外部修改或损坏时给出警告、不覆盖原文件，当前运行态偏好不丢失。偏好字段、serde 别名与迁移规则保持原有兼容。

以下字段保留解析与回写，但 CPUI **不再应用**（属于旧 egui 客户端）：

- `screen.renderer`、`screen.wgpu_backend`、`screen.vsync`；`screen.width`、`height`、`centered` 仍用于 CPUI 主窗初始尺寸（缺省 1180×780 居中）；
- `ui_setting.clear_search_on_room_select`、`scroll_to_bottom_after_send`、`reedit_draft_conflict_mode`；`auto_fetch_history_on_room_select` 与 `relation_network` 仍有对应 CPUI 偏好；
- `custom_chat` 中没有明确等价映射的 `use_local_image_viewer`、`disable_adaptive_single_panel_mode`、`remove_emoji_in_group_name`、`disable_file_type_selection`、`enable_topic_button`、`hide_group_member_avatar`、`show_message_avatar`；
- `cache_path`、`image_cache_max_bytes`、`disk_image_cache_max_bytes`、`tokio_rt_work_thread`（CPUI 使用自己的内存缓存与固定 runtime 配置）；
- `sticker_path`：**仅作为首次贴图一次性迁移来源**，之后运行时不再覆盖统一贴图根 `<data-root>/stickers`，字段保留但不再生效。

### 已废弃的 Agent 上下文

旧 egui 的内建 Agent 聊天上下文 HTTP 服务与配套全局 `ica-chat-context` skill 已废弃，CPUI 不提供对应服务。`[agent_context]` 顶层配置段不再解析也不参与 Token 联动校验；旧 TOML 中的该段会被 serde 忽略，并在下一次通过 CPUI 保存配置时移除。若仍在使用外部 Agent 工具读取本机已加载消息，需要改用其他获授权方案。

### Noticer 配置保留

旧 egui 的内建 Noticer HTTP webhook 运行时已随 egui 主体移除，**CPUI 当前暂不启动 Noticer 服务**，也不会监听配置端口。`[noticer]` 的配置模型、默认值与既有校验规则仍保留在 `ica-config` 中，CPUI 会解析、校验并原样回写；即使配置中 `enabled = true` 也不会启动服务，且不合法或引用未启用 Bridge 的 Noticer 配置仍可能阻止配置通过校验。后续 CPUI 侧的 Noticer 实现另行接入。

### 偏好与语言

`[cpui.demo]` 用于离线演示/只读，`[cpui.bridge]` 用于真实连接：

```toml
[cpui.bridge]
send_key = "CtrlEnter"
hide_images = false

[cpui.bridge.display]
dark = true
zoom = "110"

[cpui.bridge.reading]
density = "Comfortable"
sticker_sort = "newest"
```

加载优先级按模式独立判断：已存在对应 `[cpui.<mode>]` 始终以它为准；否则若旧版 CPUI JSON 存在，一次性读取 `%LOCALAPPDATA%\ica-cpui\preferences\demo.json` 或 `bridge.json`（其他平台用 `$XDG_DATA_HOME/ica-cpui/preferences`，可用 `ICA_CPUI_PREFERENCES_DIR` 覆盖）并写回 TOML，旧 JSON 保持不动且迁移后不再读取；否则按旧 egui 配置中显式写出的字段映射默认值，其余使用 CPUI 默认值。旧 JSON 损坏或不可读时保留原文件、提示警告，连接模式暂停头像与聊天图片自动请求，偏好仅本次运行生效。

在 CPUI 点击「完成」保存时同步更新对应 `[cpui.<mode>]` 与有映射关系的旧顶层字段，另一模式尚未保存过时先固化其旧字段映射；取消预览不写盘，保存失败不回滚运行态。默认跟随配置顶层 `lang`（`zh-CN`、`zh-TW`、`en-US`、`ja-JP`、`ko-KR`）；手动选择优先于 `lang`，选回「跟随配置」取消覆盖。

## 数据目录与一次性迁移

运行数据统一落在平台本地数据根（默认目录）：

- Windows：`%LOCALAPPDATA%\ica-native`
- Linux：`$XDG_DATA_HOME/ica-native`，否则 `~/.local/share/ica-native`
- macOS：`~/Library/Application Support/ica-native`

目录布局：`groups/<account-key>.json`（含演示 `demo.json`）、`shortcuts.json`、`assistant.json`、`lock.json`、`drafts/<account-key>/<room-id>.json`、`stickers/`、`data/databases/<uin>.db`、`room_downloads.json`。

优先级：`ICA_NATIVE_DATA_DIR` 总根 > 旧模块变量显式覆盖（保持原语义，已弃用）> 新默认根。旧变量包括 `ICA_CPUI_GROUPS_DIR`、`ICA_CPUI_LOCK_DIR`、`ICA_CPUI_DRAFTS_DIR`、`ICA_CPUI_PREFERENCES_DIR`、`ICA_CPUI_DATA_DIR`、`ICA_CPUI_STICKERS_DIR`；显式总根或旧模块变量覆盖的类别不自动导入、不写新根。默认下载输出为 Windows `%USERPROFILE%\Downloads\ica-native`、非 Windows 临时目录 `ica-native-downloads`，优先级为偏好`download_dir` > `ICA_NATIVE_DOWNLOADS_DIR` > `ICA_CPUI_DOWNLOADS_DIR` > 默认下载目录。系统图片查看器的临时副本位于临时目录 `ica-native-images`。

首次以默认数据根启动时，会在读取任何状态（包括应用锁）之前执行一次性迁移，从旧 CPUI 根（Windows `%LOCALAPPDATA%\ica-cpui`；Unix `$XDG_DATA_HOME` 或 `~/.local/share` 下的 `ica-cpui`）复制缺失数据到新根：

- 只复制、不移动、不删除、不改写旧源；目标已存在一律保留目标；不跟随符号链接；损坏内容（含 `lock.json`）原样复制，锁记录迁移后仍保持锁定或损坏恢复路径；
- 每个类别完成后写入 `<data-root>/.migrations/<component>.done`，失败类别不写标记并在下次启动重试；完成后用户在新根删除或修改的文件不会复活；
- SQLite 历史库连同 `-wal`/`-shm`/`-journal` 附属文件复制；
- 贴图最终根为 `<data-root>/stickers`，未完成时按顺序去重导入：旧 `ica-cpui/stickers` > TOML `sticker_path` > Icalingua++ stickers 目录 > 旧 egui 回退目录（Windows `%APPDATA%\ica-native\stickers`）；只复制合法分类/文件名与 png/jpg/jpeg/gif/webp，跳过隐藏、临时、过深与符号链接；
- 旧 egui 图片磁盘缓存（`%TEMP%\ica_native\image_cache` 等）不再使用，不迁移，可安全清理；旧 egui 草稿、锁、SQLite 历史库原本不存在；
- 设置 `ICA_NATIVE_DATA_DIR` 时不自动从任何默认旧目录导入。

**分组语义**：Bridge 下发的 `setAllChatGroups` 是基线；在 CPUI 编辑并保存后生成本地覆盖并优先显示，不回写 Bridge；「恢复默认分组」删除本地覆盖并回到最新服务器/演示分组。旧 egui 的分组修改已同步回 Bridge，不需要本地迁移；只迁移 `ica-cpui/groups` 中的 CPUI 本地覆盖。

## 使用说明

### 会话、桌面与账号

Windows 上，连接并取得会话后关闭主窗口默认隐藏到系统托盘，原进程继续接收消息。左键图标恢复，右键选择「退出」彻底退出；在任意 CPUI 窗口按 `Ctrl+Q`（macOS 为 `Cmd+Q`）也会保存草稿并完全退出，不受托盘驻留影响。可在「常用」关闭托盘驻留。离线演示、连接页或托盘不可用时正常退出。

会话列表直接使用 Bridge 下发的末条摘要，不逐群拉取聊天记录。群聊默认在群头像右下显示最后发言人，发言人名和正文分色；可在「偏好设置 → 常用」关闭叠头像。连接模式确认登录身份后按需向 QQ 官方头像服务请求视口附近头像（3 并发、192 内存槽、单张最多 96×96），关闭「加载可见头像」会取消请求并清空缓存，重启后保持关闭。离线演示使用内置插画。顶栏/成员资料支持群公告、群文件、群相册、群精华、通讯录、群管理与成员操作；群相册使用系统浏览器并依赖浏览器侧登录。

偏好设置（`Ctrl+,`）支持外观、语言（简繁英日韩/跟随配置）、缩放、字号、密度（舒适/紧凑/纯文本/QQ 2008）、发送快捷键、通知级别、夜间免打扰、会话/群助手通知模式、历史加载三档策略、启动/切换会话自动拉取历史、静默拉取、系统图片/视频查看器、贴图排序与面板布局、发送图片质量、减少动效、高对比度、托盘驻留、禁用超级表情等。偏好设置可弹出为独立窗口，取消/关闭不写盘。输入区支持草稿落盘（按账号与协议会话号，重启恢复；切换、关闭、注销前 flush；单份损坏只忽略该份）、多图发送与预览移除、引用/提及、语音录制发送、转发卡片、消息操作、搜索与相册、关系网（独立窗口）等。

本地历史库在真实连接时按账号把房间、分组快照和消息事件镜像进 SQLite；`--offline`/`--read-only` 只读打开并支持翻页与墓碑。仅支持嵌入式 SQLite 只读，暂无偏好页开关，不自动定位 Electron 数据目录。

## 开发与测试

测试组织、命令与人工复查见 [测试指南](docs/testing/README.md)。CPUI、`ica-core`、`ica-config` 三个 crate 均通过工作区 `cargo test --offline --locked --workspace` 验证；默认 `cargo test --offline --locked` 运行 CPUI（package `ica-native`）。历史 egui 专项测试与文档已随旧客户端移除，历史记录仅在 CHANGELOG 中保留。CPUI 上游 fork、光标闪烁补丁与撤销 vendor 的流程见 [docs/cpui-fork.md](docs/cpui-fork.md)。
